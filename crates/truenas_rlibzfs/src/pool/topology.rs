// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;
use std::path::Path;

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{Errno, Ioc, PoolGetPropsArgs, VdevAddArgs, VdevAttachArgs};

use crate::error::Error;
use crate::pool::config::PoolConfig;
use crate::pool::find::{Found, find_vdev};
use crate::pool::vdevs::{
    Device, Geometry, PoolVdevs, check_added_vdevs, check_like_pool, leaf_vdev, new_vdev_tree, widest_for_attach,
};
use crate::pool::{SPA_VERSION_HOLES, pool_props};
use crate::props::{PoolProp, PoolProps, Source};
use crate::zfs::Zfs;

/// Why a call refuses a device of a pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum DeviceRefusal {
    /// No vdev of the pool has the name.
    NotFound,
    /// It is a hot spare that is not in use, which libzfs does not attach to, replace, detach, take offline, bring
    /// online, clear or trim.
    HotSpare,
    /// It is a cache device, which libzfs does not attach to, replace, detach or trim.
    CacheDevice,
    /// It is a cache device, which cannot grow, brought online with `expand` or in a pool with `autoexpand` on. The
    /// kernel would bring it online and then fail.
    CacheExpand,
    /// It is in a mirror or raidz with as many devices as truenas_pylibzfs attaches to without `force`.
    TooWide {
        /// The devices it has room for.
        most: u64,
    },
    /// It is not a disk or file with a UTF-8 path, so it cannot replace itself.
    NotReplaceableByItself,
    /// It is a log device of a pool older than the version that has holes, which libzfs removes none from, since
    /// the hole it would leave is unknown to that version.
    PoolVersion {
        /// The version needed.
        least: u64,
    },
    /// The new device's path holds a NUL byte.
    NulInPath,
}

impl DeviceRefusal {
    pub(crate) fn errno(&self) -> Option<Errno> {
        match self {
            Self::NotFound => Some(Errno::ENODEV),
            _ => None,
        }
    }
}

impl fmt::Display for DeviceRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => f.write_str("is not in the pool"),
            Self::HotSpare => f.write_str("is a hot spare that is not in use"),
            Self::CacheDevice => f.write_str("is a cache device"),
            Self::CacheExpand => f.write_str("is a cache device, which cannot be expanded"),
            Self::TooWide { most } => write!(f, "is in a vdev that already has {most} devices"),
            Self::NotReplaceableByItself => f.write_str("is not a disk or file with a UTF-8 path to replace itself"),
            Self::PoolVersion { least } => write!(f, "is a log device, which needs pool version {least} to go"),
            Self::NulInPath => f.write_str("is given a new device whose path holds a NUL byte"),
        }
    }
}

pub(crate) fn device_refused(pool: &str, device: &str, reason: DeviceRefusal) -> Error {
    Error::DeviceRefused {
        pool: pool.to_owned(),
        device: device.to_owned(),
        reason,
    }
}

/// What [`Zfs::add_vdevs`] adds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddVdevsArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The vdevs.
    pub vdevs: PoolVdevs<'a>,
    /// Skips truenas_pylibzfs's policy, as [`VdevRefusal`](crate::VdevRefusal) says, and lets the kernel add a
    /// top-level vdev whose sector size is not that of the pool's other vdevs (`zpool add -f`).
    pub force: bool,
    /// Checks the vdevs against the pool and adds nothing.
    pub dry_run: bool,
}

/// What [`Zfs::attach_vdev`] attaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttachVdevArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The device or raidz to attach to, [named as `zpool` names one](crate#naming-a-vdev). A device on its own becomes
    /// a mirror with the new one, the mirror that a device is part of grows wider, and a raidz grows by it with the
    /// pool's `raidz_expansion` feature.
    pub device: &'a str,
    /// The new device.
    pub new_device: Device<'a>,
    /// Rebuilds the new device in order of its blocks, without checking their checksums until a scrub that follows,
    /// rather than resilvering it (`zpool attach -s`). It needs the pool's `device_rebuild` feature, and only
    /// mirrors take it.
    pub rebuild: bool,
    /// Attaches to a mirror of 4 devices or a raidz of 15, as truenas_pylibzfs does only with it.
    pub force: bool,
}

/// What [`Zfs::replace_vdev`] replaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplaceVdevArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The device to replace, [named as `zpool` names one](crate#naming-a-vdev).
    pub device: &'a str,
    /// The device to replace it with, or `None` for the same disk or file at its path, as after a disk there was
    /// swapped for another.
    pub new_device: Option<Device<'a>>,
    /// Rebuilds the new device rather than resilvering it, as for [`AttachVdevArgs::rebuild`].
    pub rebuild: bool,
}

impl Zfs {
    /// Adds vdevs to a pool, as truenas_pylibzfs's `add_vdevs` does: after its checks of each vdev and of their
    /// structure, and without [`AddVdevsArgs::force`] of its policy against the pool's storage vdevs. Each new leaf
    /// takes the pool's `ashift` where it is set, as `zpool add` gives it them, since the kernel only stores the
    /// property.
    ///
    /// # Errors
    ///
    /// [`Error::PoolRefused`] for the vdevs, as for [`Zfs::create_pool`], and with
    /// [`PoolRefusal::NothingToAdd`](crate::PoolRefusal::NothingToAdd), [`VdevRefusal::NotLikePool`](
    /// crate::VdevRefusal::NotLikePool) and [`VdevRefusal::NotAsWideAsPool`](crate::VdevRefusal::NotAsWideAsPool).
    /// [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `EBUSY` for a device in use or named
    /// twice, `EOVERFLOW` for one smaller than 64 MiB, `EINVAL` for a raidz or dRAID in a pool that has removed a
    /// vdev, `ENOTSUP` for hot spares or cache devices in a pool of a version without them, and
    /// `ZFS_ERR_ASHIFT_MISMATCH` without `force` for a vdev whose sector size is not the pool's.
    pub fn add_vdevs(&self, args: &AddVdevsArgs<'_>) -> Result<(), Error> {
        let pool = args.pool;
        check_added_vdevs(pool, &args.vdevs, args.force)?;
        let config = self.pool_config(pool)?;
        if !args.force
            && let Some(existing) = Geometry::existing(&config)
        {
            check_like_pool(pool, &args.vdevs, &existing)?;
        }
        if args.dry_run {
            return Ok(());
        }
        let ashift = pool_ashift(&self.pool_properties(pool)?);
        let tree = new_vdev_tree(&args.vdevs, ashift);
        self.device()
            .vdev_add(&VdevAddArgs {
                pool,
                config: &tree,
                check_ashift: !args.force,
            })
            .map_err(|e| self.pool_error(pool, e))?;
        self.log(|| format!("zpool add{} {pool}", if args.force { " -f" } else { "" }))
    }

    /// Attaches a device to a vdev, as truenas_pylibzfs's `attach_vdev` does. The new leaf is sent without an
    /// `ashift`, since the kernel takes none from a leaf it attaches.
    ///
    /// # Errors
    ///
    /// [`Error::DeviceRefused`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `ENOTSUP`
    /// for a vdev that takes no device, or a rebuild without the `device_rebuild` feature or of a raidz, `EBUSY` for
    /// a device in use, `EOVERFLOW` for one too small, `EDOM` for one whose sector size is larger than the vdev's,
    /// and `ZFS_ERR_RESILVER_IN_PROGRESS` and the others of the `ZFS_ERR_*_IN_PROGRESS` family.
    pub fn attach_vdev(&self, args: &AttachVdevArgs<'_>) -> Result<(), Error> {
        let pool = args.pool;
        let config = self.pool_config(pool)?;
        let found = find_in_tree(pool, &config, args.device)?;
        if !args.force
            && let Some(most) = widest_for_attach(found.top)
        {
            return Err(device_refused(pool, args.device, DeviceRefusal::TooWide { most }));
        }
        let leaf = new_leaf(pool, args.device, args.new_device)?;
        self.send_attach(pool, &found, leaf, false, args.rebuild)?;
        self.log(|| {
            format!(
                "zpool attach{} {pool} {} {}",
                rebuild_flag(args.rebuild),
                args.device,
                args.new_device.path()
            )
        })
    }

    /// Replaces a device with another, or with itself, as truenas_pylibzfs's `replace_vdev` does, but a device that
    /// replaces itself is the disk or file the pool has at its path, found as the name finds it. The new leaf is
    /// sent without an `ashift`, as for [`Zfs::attach_vdev`]. The old device goes once the new one is resilvered.
    ///
    /// # Errors
    ///
    /// [`Error::DeviceRefused`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, as for
    /// [`Zfs::attach_vdev`], and `ENOTSUP` for a hot spare in use replaced by a device that is not one of the
    /// pool's hot spares.
    pub fn replace_vdev(&self, args: &ReplaceVdevArgs<'_>) -> Result<(), Error> {
        let pool = args.pool;
        let config = self.pool_config(pool)?;
        let found = find_in_tree(pool, &config, args.device)?;
        let new_device = match args.new_device {
            Some(device) => device,
            None => {
                let path = found.vdev.path.as_deref().and_then(Path::to_str);
                match (found.vdev.vdev_type.as_str(), path) {
                    ("disk", Some(path)) => Device::Disk(path),
                    ("file", Some(path)) => Device::File(path),
                    _ => return Err(device_refused(pool, args.device, DeviceRefusal::NotReplaceableByItself)),
                }
            }
        };
        let leaf = new_leaf(pool, args.device, new_device)?;
        self.send_attach(pool, &found, leaf, true, args.rebuild)?;
        self.log(|| {
            let new = args.new_device.map(|device| format!(" {}", device.path()));
            format!(
                "zpool replace{} {pool} {}{}",
                rebuild_flag(args.rebuild),
                args.device,
                new.unwrap_or_default()
            )
        })
    }

    /// Detaches a device of a pool, [named as `zpool` names one](crate#naming-a-vdev), from a mirror, or a device being
    /// replaced or a hot spare in use from the vdev that holds it.
    ///
    /// # Errors
    ///
    /// [`Error::DeviceRefused`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `ENOTSUP`
    /// for a device that is in no mirror, and `EBUSY` for the last device with valid data.
    pub fn detach_vdev(&self, pool: &str, device: &str) -> Result<(), Error> {
        let config = self.pool_config(pool)?;
        let found = find_in_tree(pool, &config, device)?;
        self.device()
            .vdev_detach(pool, found.vdev.guid)
            .map_err(|e| self.pool_error(pool, e))?;
        self.log(|| format!("zpool detach {pool} {device}"))
    }

    /// Removes a top-level vdev, a hot spare that is not in use or a cache device from a pool, [named as `zpool` names
    /// one](crate#naming-a-vdev). A top-level vdev's data is copied to the others first, which goes on after the call
    /// returns, until [`Zfs::cancel_vdev_removal`] stops it.
    ///
    /// # Errors
    ///
    /// [`Error::DeviceRefused`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `EALREADY`
    /// for a vdev being removed, `EBUSY` for another removal or a hot spare in use, `EINVAL` for a raidz or a pool
    /// whose top-level vdevs differ in sector size, and `ENOTSUP` without the `device_removal` feature or for a
    /// dRAID's distributed spare.
    pub fn remove_vdev(&self, pool: &str, device: &str) -> Result<(), Error> {
        let config = self.pool_config(pool)?;
        let found = find(pool, &config, device)?;
        if found.log && config.version < SPA_VERSION_HOLES {
            let least = SPA_VERSION_HOLES;
            return Err(device_refused(pool, device, DeviceRefusal::PoolVersion { least }));
        }
        self.device()
            .vdev_remove(pool, found.vdev.guid)
            .map_err(|e| self.pool_error(pool, e))?;
        self.log(|| format!("zpool remove {pool} {device}"))
    }

    /// Stops the removal of a top-level vdev, which stays in the pool.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `ENOTACTIVE`, Linux's `ENOANO`
    /// (55), when no removal is under way.
    pub fn cancel_vdev_removal(&self, pool: &str) -> Result<(), Error> {
        self.device()
            .vdev_remove_cancel(pool)
            .map_err(|e| self.pool_error(pool, e))?;
        self.log(|| format!("zpool remove -s {pool}"))
    }

    /// A pool's configuration, from the call that can block while the pool is suspended.
    pub(crate) fn pool_config(&self, pool: &str) -> Result<PoolConfig, Error> {
        let stats = self.device().pool_stats(pool).map_err(|e| self.pool_error(pool, e))?;
        PoolConfig::new(Ioc::PoolStats, &stats.config)
    }

    pub(crate) fn pool_properties(&self, pool: &str) -> Result<PoolProps, Error> {
        let list = self
            .device()
            .pool_get_props(&PoolGetPropsArgs { pool, opt_in: &[] })
            .map_err(|e| self.pool_error(pool, e))?;
        pool_props(Ioc::PoolGetProps, &list)
    }

    /// `e`, or [`Error::NoSuchPool`] when it is the `ENOENT`, or the `EIO` of `ZFS_IOC_CLEAR`, of a pool that is not
    /// imported.
    pub(crate) fn pool_error(&self, pool: &str, e: truenas_zfs_ioctl::Error) -> Error {
        let missing =
            matches!(e.errno(), Some(Errno::ENOENT | Errno::EIO)) && self.pool_exists(pool).is_ok_and(|exists| !exists);
        if missing {
            Error::NoSuchPool(pool.to_owned())
        } else {
            e.into()
        }
    }

    fn send_attach(
        &self,
        pool: &str,
        found: &Found<'_>,
        leaf: NvList,
        replacing: bool,
        rebuild: bool,
    ) -> Result<(), Error> {
        let mut root = NvList::new();
        root.push_string("type", "root").expect("a short name");
        root.push("children", NvValue::NvlistArray(vec![leaf]))
            .expect("a short name");
        self.device()
            .vdev_attach(&VdevAttachArgs {
                pool,
                guid: found.vdev.guid,
                config: &root,
                replacing,
                rebuild,
            })
            .map_err(|e| self.pool_error(pool, e))
    }
}

pub(crate) fn find<'a>(pool: &str, config: &'a PoolConfig, device: &'a str) -> Result<Found<'a>, Error> {
    find_vdev(config, device).ok_or_else(|| device_refused(pool, device, DeviceRefusal::NotFound))
}

pub(crate) fn find_not_spare<'a>(pool: &str, config: &'a PoolConfig, device: &'a str) -> Result<Found<'a>, Error> {
    let found = find(pool, config, device)?;
    if found.spare {
        return Err(device_refused(pool, device, DeviceRefusal::HotSpare));
    }
    Ok(found)
}

pub(crate) fn find_in_tree<'a>(pool: &str, config: &'a PoolConfig, device: &'a str) -> Result<Found<'a>, Error> {
    let found = find_not_spare(pool, config, device)?;
    if found.cache {
        return Err(device_refused(pool, device, DeviceRefusal::CacheDevice));
    }
    Ok(found)
}

fn new_leaf(pool: &str, device: &str, new_device: Device<'_>) -> Result<NvList, Error> {
    if new_device.path().contains('\0') {
        return Err(device_refused(pool, device, DeviceRefusal::NulInPath));
    }
    Ok(leaf_vdev(new_device, 0))
}

fn pool_ashift(props: &PoolProps) -> u64 {
    props
        .get(PoolProp::Ashift)
        .filter(|prop| prop.source != Source::Default)
        .and_then(|prop| prop.value.as_number())
        .unwrap_or(0)
}

fn rebuild_flag(rebuild: bool) -> &'static str {
    if rebuild { " -s" } else { "" }
}

#[cfg(test)]
pub(crate) mod tests;
