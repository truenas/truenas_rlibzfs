// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Adding, attaching, replacing and removing the vdevs of a pool.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{AddVdevsArgs, AttachVdevArgs, ReplaceVdevArgs};

use super::create::{rlibzfs_new_device, rlibzfs_pool_vdevs};
use crate::call::status;
use crate::handle::{library, rlibzfs};
use crate::take::{arg, take};

/// What `rlibzfs_add_vdevs()` adds.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_add_vdevs_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The vdevs.
    pub vdevs: rlibzfs_pool_vdevs,
    /// Skips the checks that the storage vdevs are like those of the pool, that they are not too wide, that the special
    /// and dedup vdevs can lose a device where the storage vdevs can, and that the sector size is the pool's.
    pub force: MaybeUninit<bool>,
    /// Checks the vdevs against the pool, and adds nothing.
    pub dry_run: MaybeUninit<bool>,
}

/// Adds vdevs to a pool, as `zpool add` does. A RAID-Z or dRAID vdev cannot be removed again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_add_vdevs(zfs: *const rlibzfs, args: *const rlibzfs_add_vdevs_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_add_vdevs_args => AddVdevsArgs { pool, vdevs, force, dry_run });
        Ok(library(zfs)?.add_vdevs(&args)?)
    })
}

/// What `rlibzfs_attach_vdev()` attaches.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_attach_vdev_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// What to attach to, which is a RAID-Z, a device on its own or one of a mirror. It has to be given.
    pub device: *const c_char,
    /// The new device.
    pub new_device: rlibzfs_new_device,
    /// Copies the data in the order of its blocks and checks it in a scrub afterwards, as `zpool attach -s` does,
    /// rather than resilver. Only a mirror takes it.
    pub rebuild: MaybeUninit<bool>,
    /// Attaches to a mirror that has 4 devices already, or to a RAID-Z that has 15.
    pub force: MaybeUninit<bool>,
}

/// Attaches a device to a vdev, as `zpool attach` does. A device on its own becomes a mirror, and a mirror or RAID-Z
/// grows by one device. Copying the data goes on after the call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_attach_vdev(zfs: *const rlibzfs, args: *const rlibzfs_attach_vdev_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_attach_vdev_args => AttachVdevArgs { pool, device, new_device, rebuild, force });
        Ok(library(zfs)?.attach_vdev(&args)?)
    })
}

/// What `rlibzfs_replace_vdev()` replaces.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_replace_vdev_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The device to replace. It has to be given.
    pub device: *const c_char,
    /// The new device. Its path is NULL for the disk or file that is now at the path of the old one.
    pub new_device: rlibzfs_new_device,
    /// Copies the data in the order of its blocks, as for `rlibzfs_attach_vdev()`.
    pub rebuild: MaybeUninit<bool>,
}

/// Replaces a device, as `zpool replace` does. Copying the data goes on after the call returns, and the old device goes
/// once it is done.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_replace_vdev(zfs: *const rlibzfs, args: *const rlibzfs_replace_vdev_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_replace_vdev_args => ReplaceVdevArgs { pool, device, new_device, rebuild });
        Ok(library(zfs)?.replace_vdev(&args)?)
    })
}

/// Detaches a device from its mirror, or one that is being replaced or a hot spare in use from what holds it, as
/// `zpool detach` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_detach_vdev(zfs: *const rlibzfs, pool: *const c_char, device: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.detach_vdev(arg!(pool), arg!(device))?) })
}

/// Removes a top-level vdev, a cache device or a hot spare that is not in use, as `zpool remove` does. The data of a
/// top-level vdev is copied to the others first, which goes on after the call returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_remove_vdev(zfs: *const rlibzfs, pool: *const c_char, device: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.remove_vdev(arg!(pool), arg!(device))?) })
}

/// Stops the removal of a top-level vdev, which stays in the pool, as `zpool remove -s` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_cancel_vdev_removal(zfs: *const rlibzfs, pool: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.cancel_vdev_removal(arg!(pool))?) })
}
