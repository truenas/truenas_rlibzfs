// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Mounting and unmounting filesystems and snapshots.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{MountOptions, MountResourceArgs, MountXattr, UnmountResourceArgs};

use crate::call::{Fail, report};
use crate::give::{rlibzfs_names, rlibzfs_tristate};
use crate::handle::{library, rlibzfs};
use crate::take::{Take, listed, take};

/// How a mount keeps extended attributes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_mount_xattr {
    /// As the `xattr` property says.
    RLIBZFS_MOUNT_XATTR_UNSET = 0,
    /// Not at all.
    RLIBZFS_MOUNT_XATTR_OFF = 1,
    /// In the system attributes of each file.
    RLIBZFS_MOUNT_XATTR_SA = 2,
    /// In a hidden directory of each file.
    RLIBZFS_MOUNT_XATTR_DIR = 3,
}

impl Take<Option<MountXattr>> for MaybeUninit<rlibzfs_mount_xattr> {
    unsafe fn take(self) -> Result<Option<MountXattr>, Fail> {
        use rlibzfs_mount_xattr::*;
        let values = [
            (RLIBZFS_MOUNT_XATTR_UNSET, None),
            (RLIBZFS_MOUNT_XATTR_OFF, Some(MountXattr::Off)),
            (RLIBZFS_MOUNT_XATTR_SA, Some(MountXattr::Sa)),
            (RLIBZFS_MOUNT_XATTR_DIR, Some(MountXattr::Dir)),
        ];
        // SAFETY: as the caller says.
        unsafe { listed(self, &values) }
    }
}

/// What takes the place of the properties of a filesystem for one mount. The properties then have the source
/// `RLIBZFS_SOURCE_TEMPORARY`. An option that is unset leaves its property as it is.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_mount_options {
    /// Whether reads update access times.
    pub atime: MaybeUninit<rlibzfs_tristate>,
    /// Whether they do so only now and then, which counts only while `atime` is on.
    pub relatime: MaybeUninit<rlibzfs_tristate>,
    /// Whether device nodes can be opened.
    pub devices: MaybeUninit<rlibzfs_tristate>,
    /// Whether programs can be run.
    pub exec: MaybeUninit<rlibzfs_tristate>,
    /// Whether the mount is read-only. That of a pool that is imported read-only always is.
    pub readonly: MaybeUninit<rlibzfs_tristate>,
    /// Whether the set-user-ID and set-group-ID bits count.
    pub setuid: MaybeUninit<rlibzfs_tristate>,
    /// How extended attributes are kept.
    pub xattr: MaybeUninit<rlibzfs_mount_xattr>,
}

impl Take<MountOptions> for rlibzfs_mount_options {
    unsafe fn take(self) -> Result<MountOptions, Fail> {
        // SAFETY: as the caller says.
        unsafe {
            Ok(take!(&raw const self, rlibzfs_mount_options => MountOptions {
                atime, relatime, devices, exec, readonly, setuid, xattr,
            }))
        }
    }
}

/// What `rlibzfs_mount_resource()` mounts.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_mount_resource_args {
    /// The filesystem or snapshot. It has to be given.
    pub resource: *const c_char,
    /// Where to mount it, or NULL for its `mountpoint`, which a snapshot does not have.
    pub mount_point: *const c_char,
    /// What takes the place of its properties.
    pub options: rlibzfs_mount_options,
    /// Mounts a filesystem with `canmount=off`, or a redacted one, too.
    pub force: MaybeUninit<bool>,
    /// Loads the key of an encrypted filesystem from its `keylocation` when it is not loaded.
    pub load_key: MaybeUninit<bool>,
    /// Mounts the filesystems beneath it too, each that `zfs mount -a` would mount.
    pub recursive: MaybeUninit<bool>,
}

/// Mounts a filesystem or snapshot, as `zfs mount` does. What is mounted already is left as it is. `mounted` gets the
/// names of what it mounted, in that order. When it fails, what it mounted before stays mounted.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_mount_resource(
    zfs: *const rlibzfs,
    args: *const rlibzfs_mount_resource_args,
    mounted: *mut *mut rlibzfs_names,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        report(mounted, || {
            let args = take!(args, rlibzfs_mount_resource_args => MountResourceArgs {
                resource, mount_point, options, force, load_key, recursive,
            });
            Ok(library(zfs)?.mount_resource(&args)?)
        })
    }
}

/// What `rlibzfs_unmount_resource()` unmounts.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_unmount_resource_args {
    /// The filesystem or snapshot. It has to be given.
    pub resource: *const c_char,
    /// The mount point of the one mount to unmount, or NULL for each mount of the resource.
    pub mount_point: *const c_char,
    /// Unmounts the filesystems beneath it too, but for those with `mountpoint=legacy`.
    pub recursive: MaybeUninit<bool>,
    /// Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted.
    pub force: MaybeUninit<bool>,
    /// Detaches what is busy, which is then unmounted once it no longer is.
    pub lazy: MaybeUninit<bool>,
    /// Unloads the key of each encryption root among them afterwards.
    pub unload_key: MaybeUninit<bool>,
}

/// Unmounts a filesystem or snapshot in the mount namespace of the caller, as `zfs unmount` does. What is not mounted
/// is left as it is. `unmounted` gets the names of what it unmounted, in that order. When it fails, what it unmounted
/// before stays unmounted, unless what failed was unloading a key.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_unmount_resource(
    zfs: *const rlibzfs,
    args: *const rlibzfs_unmount_resource_args,
    unmounted: *mut *mut rlibzfs_names,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        report(unmounted, || {
            let args = take!(args, rlibzfs_unmount_resource_args => UnmountResourceArgs {
                resource, mount_point, recursive, force, lazy, unload_key,
            });
            Ok(library(zfs)?.unmount_resource(&args)?)
        })
    }
}

#[cfg(test)]
mod tests;
