// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Creating, changing and destroying filesystems and volumes.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{
    CloneSnapshotArgs, CreateResourceArgs, DestroyResourceArgs, InheritResourcePropertyArgs, InheritSource,
    NewResource, RenameResourceArgs, SetResourcePropertiesArgs, ZfsType,
};

use crate::call::{Fail, status};
use crate::handle::{library, rlibzfs};
use crate::key::{NewKey, rlibzfs_new_encryption};
use crate::props::rlibzfs_new_prop;
use crate::tables::rlibzfs_type;
use crate::take::{self, arg, choice, take};

/// What `rlibzfs_create_resource()` creates.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_create_resource_args {
    /// The full name. It has to be given.
    pub name: *const c_char,
    /// `RLIBZFS_TYPE_FILESYSTEM` or `RLIBZFS_TYPE_VOLUME`. It has to be given.
    pub kind: MaybeUninit<rlibzfs_type>,
    /// The size of a volume in bytes, a multiple of its `volblocksize`.
    pub size: u64,
    /// The properties to set. A volume reserves no space unless its `refreservation` is set, which can be `auto` for
    /// all that it can write.
    pub props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_props: usize,
    /// The key that makes it an encryption root, or NULL for the encryption and the key of its parent, which has to be
    /// loaded. Its `encryption` is `on` unless it is among `props`.
    pub encryption: *const rlibzfs_new_encryption,
    /// Creates the missing ancestors too, as filesystems. It is then no error when the resource exists already.
    pub parents: MaybeUninit<bool>,
    /// Mounts a new filesystem, and each new ancestor, where its `mountpoint` says. One with `canmount` other than `on`
    /// is not mounted.
    pub mount: MaybeUninit<bool>,
}

unsafe fn creation<'a>(
    args: rlibzfs_create_resource_args,
    key: Option<&'a NewKey<'_>>,
) -> Result<CreateResourceArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_create_resource_args {
            name,
            kind,
            size,
            props,
            num_props,
            encryption: _,
            parents,
            mount,
        } = args;
        let kind = match arg!(kind) {
            ZfsType::Filesystem if size != 0 => {
                return Err(Fail::argument("is given for a filesystem, which has none").at("size"));
            }
            ZfsType::Filesystem => NewResource::Filesystem,
            ZfsType::Volume => NewResource::Volume { size },
            _ => return Err(Fail::argument("is neither a filesystem nor a volume").at("kind")),
        };
        let mut args = CreateResourceArgs::new(arg!(name), kind);
        args.encryption = key.map(NewKey::encryption);
        args.parents = arg!(parents);
        args.mount = arg!(mount);
        for (name, value) in arg!(props, num_props) {
            args.set(name, value)?;
        }
        Ok(args)
    }
}

/// Creates a filesystem or volume, as `zfs create` does. Nothing is shared. A new volume is busy until udev has made
/// its device node.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_create_resource(
    zfs: *const rlibzfs,
    args: *const rlibzfs_create_resource_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take::args(args);
        let encryption = args.encryption;
        let key: Option<NewKey<'_>> = arg!(encryption);
        Ok(library(zfs)?.create_resource(&creation(args, key.as_ref())?)?)
    })
}

/// What `rlibzfs_clone_snapshot()` creates.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_clone_snapshot_args {
    /// The snapshot. It has to be given.
    pub snapshot: *const c_char,
    /// The full name of the clone, in the same pool. It has to be given.
    pub target: *const c_char,
    /// The properties to set, as for `rlibzfs_create_resource()`.
    pub props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_props: usize,
    /// Creates the missing ancestors too, as filesystems. It is then no error when the clone exists already.
    pub parents: MaybeUninit<bool>,
    /// Mounts a filesystem, and each new ancestor, as for `rlibzfs_create_resource()`.
    pub mount: MaybeUninit<bool>,
}

unsafe fn cloning<'a>(args: *const rlibzfs_clone_snapshot_args) -> Result<CloneSnapshotArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_clone_snapshot_args {
            snapshot,
            target,
            props,
            num_props,
            parents,
            mount,
        } = take::args(args);
        let mut args = CloneSnapshotArgs::new(arg!(snapshot), arg!(target));
        args.parents = arg!(parents);
        args.mount = arg!(mount);
        for (name, value) in arg!(props, num_props) {
            args.set(name, value)?;
        }
        Ok(args)
    }
}

/// Creates a filesystem or volume from a snapshot, as `zfs clone` does. It shares the encryption root of the snapshot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_clone_snapshot(
    zfs: *const rlibzfs,
    args: *const rlibzfs_clone_snapshot_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.clone_snapshot(&cloning(args)?)?) })
}

/// Promotes a clone, as `zfs promote` does. It takes over the snapshots of its origin up to the one that it was created
/// from, and the origin becomes its clone.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_promote_clone(zfs: *const rlibzfs, clone: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.promote_clone(arg!(clone))?) })
}

/// What `rlibzfs_set_resource_properties()` sets.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_set_resource_properties_args {
    /// The filesystem, volume or snapshot. It has to be given.
    pub resource: *const c_char,
    /// The properties to set. A property that is given twice takes its last value.
    pub props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_props: usize,
    /// Leaves the mounts where they are when `mountpoint` changes or `canmount` turns `off`, until the filesystem is
    /// next mounted.
    pub no_remount: MaybeUninit<bool>,
}

unsafe fn setting<'a>(
    args: *const rlibzfs_set_resource_properties_args,
) -> Result<SetResourcePropertiesArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_set_resource_properties_args {
            resource,
            props,
            num_props,
            no_remount,
        } = take::args(args);
        let mut args = SetResourcePropertiesArgs::new(arg!(resource));
        let no_remount: bool = arg!(no_remount);
        args.remount = !no_remount;
        for (name, value) in arg!(props, num_props) {
            args.set(name, value)?;
        }
        Ok(args)
    }
}

/// Sets properties of a filesystem, volume or snapshot, as `zfs set` does. The kernel sets each on its own, so when
/// `failures` lists some that it could not set, the others are set. The mounts of the filesystem follow, but nothing is
/// shared again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_set_resource_properties(
    zfs: *const rlibzfs,
    args: *const rlibzfs_set_resource_properties_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.set_resource_properties(&setting(args)?)?) })
}

/// Where the value of a property comes from once the one that is set is cleared.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_inherit_source {
    /// From the parent, or the default for a property that is not inherited.
    RLIBZFS_INHERIT_SOURCE_PARENT = 0,
    /// From the send stream that the resource was received from, if that has one, as `zfs inherit -S` takes it.
    RLIBZFS_INHERIT_SOURCE_RECEIVED = 1,
}

choice!(InheritSource => rlibzfs_inherit_source {
    Parent: RLIBZFS_INHERIT_SOURCE_PARENT,
    Received: RLIBZFS_INHERIT_SOURCE_RECEIVED,
});

/// What `rlibzfs_inherit_resource_property()` clears.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_inherit_resource_property_args {
    /// The filesystem, volume or snapshot. It has to be given.
    pub resource: *const c_char,
    /// The name of the property. It has to be given.
    pub property: *const c_char,
    /// Where the value then comes from.
    pub source: MaybeUninit<rlibzfs_inherit_source>,
}

/// Clears a property that is set on a filesystem, volume or snapshot, as `zfs inherit` does. The mounts of the
/// filesystem follow.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_inherit_resource_property(
    zfs: *const rlibzfs,
    args: *const rlibzfs_inherit_resource_property_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_inherit_resource_property_args => InheritResourcePropertyArgs {
            resource, property, source,
        });
        Ok(library(zfs)?.inherit_resource_property(&args)?)
    })
}

/// What `rlibzfs_rename_resource()` renames.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_rename_resource_args {
    /// The filesystem or volume. It has to be given.
    pub resource: *const c_char,
    /// Its new full name, in the same pool. It has to be given.
    pub to: *const c_char,
    /// Creates the missing ancestors of the new name, as filesystems.
    pub parents: MaybeUninit<bool>,
    /// Leaves each mount where it is.
    pub no_unmount: MaybeUninit<bool>,
    /// Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted.
    pub force_unmount: MaybeUninit<bool>,
}

/// Renames a filesystem or volume with everything beneath it, as `zfs rename` does. What is mounted is unmounted first,
/// and mounted again where it then belongs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_rename_resource(
    zfs: *const rlibzfs,
    args: *const rlibzfs_rename_resource_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_rename_resource_args => RenameResourceArgs {
            resource, to, parents, no_unmount, force_unmount,
        });
        Ok(library(zfs)?.rename_resource(&args)?)
    })
}

/// What `rlibzfs_destroy_resource()` destroys.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_destroy_resource_args {
    /// The filesystem or volume. It has to be given.
    pub resource: *const c_char,
    /// Destroys everything beneath it and all of the snapshots too, which needs root.
    pub recursive: MaybeUninit<bool>,
    /// Destroys the clones of the snapshots too, wherever they are, with everything beneath them. It implies
    /// `recursive`.
    pub clones: MaybeUninit<bool>,
    /// Releases the holds of the snapshots first.
    pub release_holds: MaybeUninit<bool>,
    /// Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted.
    pub force_unmount: MaybeUninit<bool>,
    /// Marks a snapshot that has holds or clones left, so that it is destroyed once the last of them goes, rather than
    /// failing for it. What it is a snapshot of stays until then.
    pub defer: MaybeUninit<bool>,
}

/// Destroys a filesystem or volume, as `zfs destroy` does. A recursive destroy goes on past what it cannot destroy, and
/// then fails with `RLIBZFS_E_RESOURCE_NOT_DESTROYED` and what is left in `failures`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_destroy_resource(
    zfs: *const rlibzfs,
    args: *const rlibzfs_destroy_resource_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_destroy_resource_args => DestroyResourceArgs {
            resource, recursive, clones, release_holds, force_unmount, defer,
        });
        Ok(library(zfs)?.destroy_resource(&args)?)
    })
}

#[cfg(test)]
mod tests;
