// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Creating and destroying pools.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{CreatePoolArgs, DestroyPoolArgs, Device, Parity, PoolVdevs, VdevSpec};

use crate::call::{Fail, status};
use crate::handle::{library, rlibzfs};
use crate::key::{NewKey, rlibzfs_new_encryption};
use crate::props::rlibzfs_new_prop;
use crate::take::{self, Take, arg, listed, take};

/// A device to make a vdev of.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_new_device {
    /// Its absolute path. It has to be given.
    pub path: *const c_char,
    /// Whether it is a file, which has to exist, rather than a disk or a partition. A whole disk is used as it is, with
    /// no partition table written.
    pub is_file: MaybeUninit<bool>,
}

impl<'a> Take<Device<'a>> for rlibzfs_new_device {
    unsafe fn take(self) -> Result<Device<'a>, Fail> {
        let Self { path, is_file } = self;
        // SAFETY: as the caller says.
        let (path, is_file) = unsafe { (arg!(path), arg!(is_file)) };
        Ok(match is_file {
            true => Device::File(path),
            false => Device::Disk(path),
        })
    }
}

impl<'a> Take<Option<Device<'a>>> for rlibzfs_new_device {
    unsafe fn take(self) -> Result<Option<Device<'a>>, Fail> {
        let Self { path, is_file } = self;
        // SAFETY: as the caller says.
        let is_file: bool = unsafe { arg!(is_file) };
        if path.is_null() && !is_file {
            return Ok(None);
        }
        // SAFETY: as the caller says.
        unsafe { self.take() }.map(Some)
    }
}

/// How a new vdev uses its devices.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_vdev_layout {
    /// One device on its own.
    RLIBZFS_VDEV_LAYOUT_DEVICE = 0,
    /// A mirror.
    RLIBZFS_VDEV_LAYOUT_MIRROR = 1,
    /// A RAID-Z that can lose one device.
    RLIBZFS_VDEV_LAYOUT_RAIDZ1 = 2,
    /// A RAID-Z that can lose two devices.
    RLIBZFS_VDEV_LAYOUT_RAIDZ2 = 3,
    /// A RAID-Z that can lose three devices.
    RLIBZFS_VDEV_LAYOUT_RAIDZ3 = 4,
    /// A dRAID that can lose one device.
    RLIBZFS_VDEV_LAYOUT_DRAID1 = 5,
    /// A dRAID that can lose two devices.
    RLIBZFS_VDEV_LAYOUT_DRAID2 = 6,
    /// A dRAID that can lose three devices.
    RLIBZFS_VDEV_LAYOUT_DRAID3 = 7,
}

/// A new top-level vdev.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_vdev_spec {
    /// How it uses its devices.
    pub layout: MaybeUninit<rlibzfs_vdev_layout>,
    /// Its devices.
    pub devices: *const rlibzfs_new_device,
    /// How many there are.
    pub num_devices: usize,
    /// For a dRAID only, how many devices of a redundancy group hold data, or 0 for what the devices leave after the
    /// parity and the spares, at most 8.
    pub draid_data: u64,
    /// For a dRAID only, how many distributed spares it has, at most 100.
    pub draid_spares: u64,
}

#[derive(Clone, Copy)]
enum Layout {
    Device,
    Mirror,
    RaidZ(Parity),
    DRaid(Parity),
}

impl<'a> Take<VdevSpec<'a>> for rlibzfs_vdev_spec {
    unsafe fn take(self) -> Result<VdevSpec<'a>, Fail> {
        use rlibzfs_vdev_layout::*;
        let layouts = [
            (RLIBZFS_VDEV_LAYOUT_DEVICE, Layout::Device),
            (RLIBZFS_VDEV_LAYOUT_MIRROR, Layout::Mirror),
            (RLIBZFS_VDEV_LAYOUT_RAIDZ1, Layout::RaidZ(Parity::Single)),
            (RLIBZFS_VDEV_LAYOUT_RAIDZ2, Layout::RaidZ(Parity::Double)),
            (RLIBZFS_VDEV_LAYOUT_RAIDZ3, Layout::RaidZ(Parity::Triple)),
            (RLIBZFS_VDEV_LAYOUT_DRAID1, Layout::DRaid(Parity::Single)),
            (RLIBZFS_VDEV_LAYOUT_DRAID2, Layout::DRaid(Parity::Double)),
            (RLIBZFS_VDEV_LAYOUT_DRAID3, Layout::DRaid(Parity::Triple)),
        ];
        let Self {
            layout,
            devices,
            num_devices,
            draid_data,
            draid_spares,
        } = self;
        // SAFETY: as the caller says.
        let (layout, devices): (_, Vec<Device<'a>>) = unsafe {
            (
                listed(layout, &layouts).map_err(|fail| fail.at("layout"))?,
                arg!(devices, num_devices),
            )
        };
        if !matches!(layout, Layout::DRaid(_)) {
            for (field, given) in [("draid_data", draid_data), ("draid_spares", draid_spares)] {
                if given != 0 {
                    return Err(Fail::argument("is given for a vdev that is no dRAID").at(field));
                }
            }
        }
        Ok(match layout {
            Layout::Device => match devices[..] {
                [device] => VdevSpec::Device(device),
                _ => {
                    let why = format!("is {num_devices}, and a layout has to be given for any number but 1");
                    return Err(Fail::argument(why).at("num_devices"));
                }
            },
            Layout::Mirror => VdevSpec::Mirror(devices),
            Layout::RaidZ(parity) => VdevSpec::RaidZ { parity, devices },
            Layout::DRaid(parity) => VdevSpec::DRaid {
                parity,
                data: (draid_data != 0).then_some(draid_data),
                spares: draid_spares,
                devices,
            },
        })
    }
}

/// The new vdevs of a pool, by what they hold.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_pool_vdevs {
    /// Those that hold the data. A new pool has to have one.
    pub storage: *const rlibzfs_vdev_spec,
    /// How many there are.
    pub num_storage: usize,
    /// Those of the intent log, each a device or a mirror.
    pub log: *const rlibzfs_vdev_spec,
    /// How many there are.
    pub num_log: usize,
    /// Those for metadata and small blocks, none a dRAID.
    pub special: *const rlibzfs_vdev_spec,
    /// How many there are.
    pub num_special: usize,
    /// Those for the dedup table, none a dRAID.
    pub dedup: *const rlibzfs_vdev_spec,
    /// How many there are.
    pub num_dedup: usize,
    /// The cache devices.
    pub cache: *const rlibzfs_new_device,
    /// How many there are.
    pub num_cache: usize,
    /// The hot spares.
    pub spares: *const rlibzfs_new_device,
    /// How many there are.
    pub num_spares: usize,
}

impl<'a> Take<PoolVdevs<'a>> for rlibzfs_pool_vdevs {
    unsafe fn take(self) -> Result<PoolVdevs<'a>, Fail> {
        let Self {
            storage,
            num_storage,
            log,
            num_log,
            special,
            num_special,
            dedup,
            num_dedup,
            cache,
            num_cache,
            spares,
            num_spares,
        } = self;
        // SAFETY: as the caller says.
        unsafe {
            Ok(PoolVdevs {
                storage: arg!(storage, num_storage),
                log: arg!(log, num_log),
                special: arg!(special, num_special),
                dedup: arg!(dedup, num_dedup),
                cache: arg!(cache, num_cache),
                spares: arg!(spares, num_spares),
            })
        }
    }
}

/// What `rlibzfs_create_pool()` creates.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_create_pool_args {
    /// The name. It has to be given.
    pub name: *const c_char,
    /// The vdevs.
    pub vdevs: rlibzfs_pool_vdevs,
    /// The pool properties to set.
    pub props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_props: usize,
    /// The names of features to enable, such as `zstd_compress`. Those that the module supports and the
    /// `compatibility` property allows are enabled without it.
    pub features: *const *const c_char,
    /// How many there are.
    pub num_features: usize,
    /// The names of features to leave disabled.
    pub disabled_features: *const *const c_char,
    /// How many there are.
    pub num_disabled_features: usize,
    /// The properties to set on the root dataset.
    pub root_props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_root_props: usize,
    /// The key that makes the root dataset an encryption root, or NULL for one that is not encrypted.
    pub encryption: *const rlibzfs_new_encryption,
    /// Skips the checks that the storage vdevs are alike, that each can lose a device unless it is a single one, that a
    /// mirror has at most 4 devices and a RAID-Z at most 15, and that the special and dedup vdevs can lose a device
    /// where the storage vdevs can.
    pub force: MaybeUninit<bool>,
    /// Checks everything that can be checked without the kernel, and creates nothing.
    pub dry_run: MaybeUninit<bool>,
    /// Mounts the root dataset where its `mountpoint` says, unless its `canmount` is not `on`.
    pub mount: MaybeUninit<bool>,
}

unsafe fn creation<'a>(
    args: rlibzfs_create_pool_args,
    key: Option<&'a NewKey<'_>>,
) -> Result<CreatePoolArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_create_pool_args {
            name,
            vdevs,
            props,
            num_props,
            features,
            num_features,
            disabled_features,
            num_disabled_features,
            root_props,
            num_root_props,
            encryption: _,
            force,
            dry_run,
            mount,
        } = args;
        let mut args = CreatePoolArgs::new(arg!(name), arg!(vdevs));
        args.encryption = key.map(NewKey::encryption);
        args.force = arg!(force);
        args.dry_run = arg!(dry_run);
        args.mount = arg!(mount);
        for (name, value) in arg!(props, num_props) {
            args.set(name, value)?;
        }
        for feature in arg!(features, num_features) {
            args.feature(feature, true)?;
        }
        for feature in arg!(disabled_features, num_disabled_features) {
            args.feature(feature, false)?;
        }
        for (name, value) in arg!(root_props, num_root_props) {
            args.set_root_dataset(name, value)?;
        }
        Ok(args)
    }
}

/// Creates a pool and its root dataset, as `zpool create` does. Nothing is shared.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_create_pool(zfs: *const rlibzfs, args: *const rlibzfs_create_pool_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take::args(args);
        let encryption = args.encryption;
        let key: Option<NewKey<'_>> = arg!(encryption);
        Ok(library(zfs)?.create_pool(&creation(args, key.as_ref())?)?)
    })
}

/// What `rlibzfs_destroy_pool()` destroys.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_destroy_pool_args {
    /// The pool. It has to be given.
    pub name: *const c_char,
    /// Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted.
    pub force: MaybeUninit<bool>,
}

/// Destroys a pool, as `zpool destroy` does. It unmounts everything in the pool first. It fails with `EBUSY` while a
/// resource of the pool is open, such as a volume.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_destroy_pool(zfs: *const rlibzfs, args: *const rlibzfs_destroy_pool_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_destroy_pool_args => DestroyPoolArgs { name, force });
        Ok(library(zfs)?.destroy_pool(&args)?)
    })
}

#[cfg(test)]
mod tests;
