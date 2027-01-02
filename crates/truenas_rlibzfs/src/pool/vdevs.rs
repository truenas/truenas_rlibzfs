// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fs::File;
use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::{fmt, io};

use truenas_nvpair::{NvList, NvValue};
use truenas_ros::AT_FDCWD;
use truenas_ros::sync_fs::{AtFlags, OFlag, OpenHow, ResolveFlag, Statx, StatxMask, openat2, statx};
use truenas_zfs_ioctl::Errno;

use crate::error::Error;
use crate::pool::config::{PoolConfig, Vdev};
use crate::resource::NameError;

/// The widest mirror and raidz that truenas_pylibzfs creates without `force` (`PYLIBZFS_MAX_MIRROR_WIDTH` and
/// `PYLIBZFS_MAX_RAIDZ_WIDTH`, `src/truenas_pylibzfs.h`).
const MAX_MIRROR_WIDTH: u64 = 4;
const MAX_RAIDZ_WIDTH: u64 = 15;
/// The most devices and distributed spares a dRAID takes (`VDEV_DRAID_MAX_CHILDREN`, `include/sys/fs/zfs.h`, and
/// the limit of `draid_config_by_type`, `cmd/zpool/zpool_vdev.c`).
const MAX_DRAID_DEVICES: u64 = 255;
const MAX_DRAID_SPARES: u64 = 100;
/// The data devices of a dRAID's redundancy group when none are given (`draid_config_by_type`).
const DEFAULT_DRAID_DATA: u64 = 8;

const S_IFMT: u16 = 0o170_000;
const S_IFBLK: u16 = 0o060_000;

pub(crate) fn is_block_device(stat: &Statx) -> bool {
    stat.mode() & S_IFMT == S_IFBLK
}

/// How many devices' worth of parity a raidz or dRAID vdev keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Parity {
    /// One, as `raidz1` and `draid1`.
    Single,
    /// Two, as `raidz2` and `draid2`.
    Double,
    /// Three, as `raidz3` and `draid3`.
    Triple,
}

impl Parity {
    /// The number of devices' worth.
    pub fn level(self) -> u64 {
        match self {
            Self::Single => 1,
            Self::Double => 2,
            Self::Triple => 3,
        }
    }
}

/// A device of a new vdev, by its path, which the kernel opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device<'a> {
    /// A disk or a partition, a block device. A whole disk is used as it is, with no partition table written, as
    /// truenas_pylibzfs uses one, where `zpool create` partitions it first.
    Disk(&'a str),
    /// A file, which must exist.
    File(&'a str),
}

impl<'a> Device<'a> {
    /// The path.
    pub fn path(self) -> &'a str {
        match self {
            Self::Disk(path) | Self::File(path) => path,
        }
    }
}

/// A new top-level vdev, as truenas_pylibzfs's `create_vdev_spec` describes one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum VdevSpec<'a> {
    /// A device on its own.
    Device(Device<'a>),
    /// A mirror of the devices.
    Mirror(Vec<Device<'a>>),
    /// A raidz of the devices.
    RaidZ {
        /// Its parity.
        parity: Parity,
        /// Its devices.
        devices: Vec<Device<'a>>,
    },
    /// A dRAID of the devices, in redundancy groups of `data` devices and the parity, with `spares` distributed
    /// spares among them.
    DRaid {
        /// The parity of each redundancy group.
        parity: Parity,
        /// The data devices of a redundancy group, or `None` for what the devices leave after the parity and
        /// spares, at most 8, as `zpool create` picks them.
        data: Option<u64>,
        /// The distributed spares, at most 100.
        spares: u64,
        /// Its devices.
        devices: Vec<Device<'a>>,
    },
}

impl VdevSpec<'_> {
    fn redundancy(&self) -> u64 {
        match self {
            Self::Device(_) => 0,
            Self::Mirror(_) => 1,
            Self::RaidZ { parity, .. } | Self::DRaid { parity, .. } => parity.level(),
        }
    }

    fn devices(&self) -> &[Device<'_>] {
        match self {
            Self::Device(device) => std::slice::from_ref(device),
            Self::Mirror(devices) | Self::RaidZ { devices, .. } | Self::DRaid { devices, .. } => devices,
        }
    }

    fn same_type(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Device(a), Self::Device(b)) => std::mem::discriminant(a) == std::mem::discriminant(b),
            (Self::Mirror(_), Self::Mirror(_)) => true,
            (Self::RaidZ { parity: a, .. }, Self::RaidZ { parity: b, .. })
            | (Self::DRaid { parity: a, .. }, Self::DRaid { parity: b, .. }) => a == b,
            _ => false,
        }
    }
}

/// The new vdevs of a pool, by what they hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PoolVdevs<'a> {
    /// The vdevs that hold the data.
    pub storage: Vec<VdevSpec<'a>>,
    /// The vdevs of the intent log, each a device or a mirror.
    pub log: Vec<VdevSpec<'a>>,
    /// The vdevs of the special allocation class, for metadata and small blocks. None is a dRAID.
    pub special: Vec<VdevSpec<'a>>,
    /// The vdevs of the dedup table. None is a dRAID.
    pub dedup: Vec<VdevSpec<'a>>,
    /// The cache devices.
    pub cache: Vec<Device<'a>>,
    /// The hot spares.
    pub spares: Vec<Device<'a>>,
}

impl PoolVdevs<'_> {
    fn is_empty(&self) -> bool {
        self.storage.is_empty()
            && self.log.is_empty()
            && self.special.is_empty()
            && self.dedup.is_empty()
            && self.cache.is_empty()
            && self.spares.is_empty()
    }
}

/// A class of a pool's vdevs, as [`PoolVdevs`] takes them for a new pool, [`PoolConfig::vdevs`] lists them in a pool's
/// configuration and a [`VdevRefusal`] names the one it is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VdevClass {
    /// [`PoolVdevs::storage`].
    Storage,
    /// [`PoolVdevs::log`].
    Log,
    /// [`PoolVdevs::special`].
    Special,
    /// [`PoolVdevs::dedup`].
    Dedup,
    /// [`PoolVdevs::cache`].
    Cache,
    /// [`PoolVdevs::spares`].
    Spare,
}

impl fmt::Display for VdevClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Storage => "storage",
            Self::Log => "log",
            Self::Special => "special",
            Self::Dedup => "dedup",
            Self::Cache => "cache",
            Self::Spare => "spare",
        })
    }
}

/// Why a new vdev is refused, as truenas_pylibzfs refuses it. Without `force`, all but [`VdevRefusal::NulInPath`],
/// [`VdevRefusal::NotDeviceOrMirror`], [`VdevRefusal::DRaid`] and those of a dRAID's own layout are checked too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum VdevRefusal {
    /// A device's path holds a NUL byte.
    NulInPath,
    /// A log vdev is neither a device nor a mirror.
    NotDeviceOrMirror,
    /// A special or dedup vdev is a dRAID.
    DRaid,
    /// It has fewer devices than its type needs: a mirror or `raidz1` 2, a `raidz2` 3 and a `raidz3` 4, and a dRAID
    /// its data devices, parity and spares.
    TooFewDevices {
        /// The fewest it needs.
        least: u64,
    },
    /// It has more devices than its type takes: 4 for a mirror and 15 for a raidz, as truenas_pylibzfs takes them,
    /// and 255 for a dRAID.
    TooManyDevices {
        /// The most it takes.
        most: u64,
    },
    /// A storage vdev is of another type than the first.
    NotLikeFirst,
    /// A storage vdev has another number of devices than the first.
    NotAsWideAsFirst,
    /// A storage vdev added to a pool is not of the type and parity of the pool's first storage vdev.
    NotLikePool,
    /// A storage vdev added to a pool has another number of devices than the pool's first storage vdev.
    NotAsWideAsPool,
    /// A special or dedup vdev has no redundancy, where the storage vdevs have some.
    NoRedundancy,
    /// A dRAID has more than 100 distributed spares.
    TooManySpares,
    /// A dRAID is given no data devices, or its devices leave none after the parity and spares.
    NoDataDevices,
    /// A special or dedup vdev is in a pool whose `allocation_classes` feature is not enabled.
    NoAllocationClasses,
}

impl fmt::Display for VdevRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NulInPath => f.write_str("has a device path with a NUL byte"),
            Self::NotDeviceOrMirror => f.write_str("must be a device or a mirror"),
            Self::DRaid => f.write_str("cannot be a dRAID"),
            Self::TooFewDevices { least } => write!(f, "needs at least {least} devices"),
            Self::TooManyDevices { most } => write!(f, "takes at most {most} devices"),
            Self::NotLikeFirst => f.write_str("is not of the first storage vdev's type"),
            Self::NotAsWideAsFirst => f.write_str("does not have as many devices as the first storage vdev"),
            Self::NotLikePool => f.write_str("is not of the type and parity of the pool's storage vdevs"),
            Self::NotAsWideAsPool => f.write_str("does not have as many devices as the pool's storage vdevs"),
            Self::NoRedundancy => f.write_str("has no redundancy, which the storage vdevs have"),
            Self::TooManySpares => write!(f, "has more than {MAX_DRAID_SPARES} distributed spares"),
            Self::NoDataDevices => f.write_str("leaves no data devices"),
            Self::NoAllocationClasses => f.write_str("needs the pool's allocation_classes feature"),
        }
    }
}

/// Why a pool is not created, changed, destroyed or exported as asked.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum PoolRefusal {
    /// The name is not one libzfs gives a new pool.
    BadName(NameError),
    /// No storage vdev is given.
    NoStorage,
    /// No vdev is given to add.
    NothingToAdd,
    /// A dedup table prune is given a percentage outside 1 to 100, or an age of no days or of as many as have passed
    /// since 1970. The kernel refuses that age only after it marks a prune as running, and then refuses every later
    /// prune of the pool with `EALREADY` until the pool is imported again.
    PruneAmount,
    /// A pool from before feature flags has `compatibility=legacy`, which `zpool upgrade` does not upgrade.
    LegacyCompatibility,
    /// A trim of a whole pool is started, and none of its devices supports trimming. [`Error::errno`] returns
    /// `ENOTSUP`, as the kernel does for each of them.
    NoTrimSupport,
    /// The trims of a whole pool are suspended or canceled, and none of its devices has one. [`Error::errno`] returns
    /// `ESRCH`, as the kernel does for each of them.
    NotTrimming,
    /// A scan is refused because a scrub runs. [`Error::errno`] returns `EBUSY`, as the kernel does.
    Scrubbing,
    /// A scan is refused because a scrub is paused. [`Error::errno`] returns `EBUSY`, as the kernel does.
    ScrubPaused,
    /// A scan is refused because an error scrub runs. [`Error::errno`] returns `EBUSY`, as the kernel does.
    ErrorScrubbing,
    /// A scan is refused because an error scrub is paused. [`Error::errno`] returns `EBUSY`, as the kernel does.
    ErrorScrubPaused,
    /// A scan is refused because a resilver runs. [`Error::errno`] returns `EBUSY`, as the kernel does.
    Resilvering,
    /// A scan is refused because a sequential rebuild runs. [`Error::errno`] returns `EBUSY`, as the kernel does.
    Rebuilding,
    /// No scrub is there to stop. [`Error::errno`] returns `ENOENT`, as the kernel does.
    NotScrubbing,
    /// A scan needs the feature, which the pool does not have enabled. [`Error::errno`] returns `ENOTSUP`, as the
    /// kernel does.
    NeedsFeature(&'static str),
    /// Resources of a pool to destroy or export are mounted at the named mount points, deepest first, and the call
    /// does not unmount them. A snapshot in `.zfs/snapshot` is not named, since it goes with the mount of its
    /// filesystem. [`Error::errno`] returns `EBUSY`, as the kernel does.
    Mounted(Vec<PathBuf>),
    /// A vdev is refused.
    Vdev {
        /// Which of the pool's vdevs it is.
        class: VdevClass,
        /// Its place among them, from 0.
        index: usize,
        /// Why.
        reason: VdevRefusal,
    },
}

impl PoolRefusal {
    pub(crate) fn errno(&self) -> Option<Errno> {
        match self {
            Self::NoTrimSupport => Some(Errno::ENOTSUP),
            Self::NotTrimming => Some(Errno::ESRCH),
            Self::Scrubbing
            | Self::ScrubPaused
            | Self::ErrorScrubbing
            | Self::ErrorScrubPaused
            | Self::Resilvering
            | Self::Rebuilding
            | Self::Mounted(_) => Some(Errno::EBUSY),
            Self::NotScrubbing => Some(Errno::ENOENT),
            Self::NeedsFeature(_) => Some(Errno::ENOTSUP),
            _ => None,
        }
    }
}

impl fmt::Display for PoolRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadName(why) => write!(f, "has a bad name: {why}"),
            Self::NoStorage => f.write_str("needs at least one storage vdev"),
            Self::NothingToAdd => f.write_str("is given no vdev to add"),
            Self::PruneAmount => f.write_str("is given a dedup table prune amount out of range"),
            Self::LegacyCompatibility => f.write_str("has compatibility=legacy, so it is not upgraded"),
            Self::NoTrimSupport => f.write_str("has no device that supports trimming"),
            Self::NotTrimming => f.write_str("has no trim to stop"),
            Self::Scrubbing => f.write_str("has a scrub running"),
            Self::ScrubPaused => f.write_str("has a paused scrub"),
            Self::ErrorScrubbing => f.write_str("has an error scrub running"),
            Self::ErrorScrubPaused => f.write_str("has a paused error scrub"),
            Self::Resilvering => f.write_str("has a resilver running"),
            Self::Rebuilding => f.write_str("has a rebuild running"),
            Self::NotScrubbing => f.write_str("has no scrub to stop"),
            Self::NeedsFeature(feature) => write!(f, "does not have the {feature} feature enabled"),
            Self::Mounted(points) => write!(f, "has mounts, which the call does not unmount: {points:?}"),
            Self::Vdev { class, index, reason } => write!(f, "has a {class} vdev {index} that {reason}"),
        }
    }
}

pub(crate) fn pool_refused(pool: &str, reason: PoolRefusal) -> Error {
    Error::PoolRefused {
        pool: pool.to_owned(),
        reason,
    }
}

/// A dRAID's layout: data devices, distributed spares and redundancy groups per slice, as `draid_config_by_type`
/// works them out.
struct DRaidLayout {
    data: u64,
    spares: u64,
    groups: u64,
}

fn draid_layout(parity: u64, data: Option<u64>, spares: u64, devices: u64) -> Result<DRaidLayout, VdevRefusal> {
    if spares > MAX_DRAID_SPARES {
        return Err(VdevRefusal::TooManySpares);
    }
    let data = match data {
        Some(data) => data,
        None if devices > spares + parity => (devices - spares - parity).min(DEFAULT_DRAID_DATA),
        None => return Err(VdevRefusal::NoDataDevices),
    };
    if data == 0 {
        return Err(VdevRefusal::NoDataDevices);
    }
    if devices > MAX_DRAID_DEVICES {
        return Err(VdevRefusal::TooManyDevices {
            most: MAX_DRAID_DEVICES,
        });
    }
    let least = data.saturating_add(parity).saturating_add(spares);
    if devices < least {
        return Err(VdevRefusal::TooFewDevices { least });
    }
    let width = data + parity;
    let groups = (1..)
        .find(|groups| (groups * width).is_multiple_of(devices - spares))
        .expect("a multiple");
    Ok(DRaidLayout { data, spares, groups })
}

fn refuse(pool: &str, class: VdevClass, index: usize, reason: VdevRefusal) -> Error {
    pool_refused(pool, PoolRefusal::Vdev { class, index, reason })
}

/// The checks of truenas_pylibzfs's `create_pool` on the vdevs (`py_zfs_pool_create.c`).
pub(crate) fn check_new_vdevs(pool: &str, vdevs: &PoolVdevs<'_>, force: bool) -> Result<(), Error> {
    let refuse = |class, index, reason| refuse(pool, class, index, reason);
    check_layouts(pool, vdevs)?;
    let Some(first) = vdevs.storage.first() else {
        return Err(pool_refused(pool, PoolRefusal::NoStorage));
    };
    check_structure(pool, vdevs)?;
    if force {
        return Ok(());
    }
    for (index, spec) in vdevs.storage.iter().enumerate() {
        let least = match spec {
            VdevSpec::Mirror(_) => 2,
            VdevSpec::RaidZ { parity, .. } => parity.level() + 1,
            _ => 0,
        };
        if (spec.devices().len() as u64) < least {
            return Err(refuse(VdevClass::Storage, index, VdevRefusal::TooFewDevices { least }));
        }
        if !spec.same_type(first) {
            return Err(refuse(VdevClass::Storage, index, VdevRefusal::NotLikeFirst));
        }
        if spec.devices().len() != first.devices().len() {
            return Err(refuse(VdevClass::Storage, index, VdevRefusal::NotAsWideAsFirst));
        }
    }
    check_first_width(pool, first)?;
    check_redundancy(pool, vdevs, first.redundancy())
}

/// The checks of truenas_pylibzfs's `add_vdevs` on the vdevs alone (`py_zfs_do_add_vdevs`).
pub(crate) fn check_added_vdevs(pool: &str, vdevs: &PoolVdevs<'_>, force: bool) -> Result<(), Error> {
    check_layouts(pool, vdevs)?;
    if vdevs.is_empty() {
        return Err(pool_refused(pool, PoolRefusal::NothingToAdd));
    }
    check_structure(pool, vdevs)?;
    match vdevs.storage.first() {
        Some(first) if !force => check_first_width(pool, first),
        _ => Ok(()),
    }
}

/// truenas_pylibzfs's policy for vdevs added to a pool whose first storage vdev is `existing`
/// (`validate_add_topology`).
pub(crate) fn check_like_pool(pool: &str, vdevs: &PoolVdevs<'_>, existing: &Geometry<'_>) -> Result<(), Error> {
    check_redundancy(pool, vdevs, existing.parity)?;
    for (index, spec) in vdevs.storage.iter().enumerate() {
        let geometry = Geometry::of(spec);
        if (geometry.kind, geometry.parity) != (existing.kind, existing.parity) {
            return Err(refuse(pool, VdevClass::Storage, index, VdevRefusal::NotLikePool));
        }
        if geometry.width != existing.width {
            return Err(refuse(pool, VdevClass::Storage, index, VdevRefusal::NotAsWideAsPool));
        }
    }
    Ok(())
}

/// The type, parity and number of devices of a storage vdev, as truenas_pylibzfs compares them (`pool_storage_info_t`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Geometry<'a> {
    kind: &'a str,
    parity: u64,
    width: usize,
}

impl Geometry<'_> {
    fn of(spec: &VdevSpec<'_>) -> Geometry<'static> {
        let kind = match spec {
            VdevSpec::Device(Device::Disk(_)) => "disk",
            VdevSpec::Device(Device::File(_)) => "file",
            VdevSpec::Mirror(_) => "mirror",
            VdevSpec::RaidZ { .. } => "raidz",
            VdevSpec::DRaid { .. } => "draid",
        };
        let width = match spec {
            VdevSpec::Device(_) => 0,
            spec => spec.devices().len(),
        };
        Geometry {
            kind,
            parity: spec.redundancy(),
            width,
        }
    }

    /// The pool's first storage vdev, as `pool_get_storage_info` finds it, but past holes and indirect vdevs, which
    /// `zpool add` passes over too (`get_replication`, `cmd/zpool/zpool_vdev.c`).
    pub(crate) fn existing(config: &PoolConfig) -> Option<Geometry<'_>> {
        let top = config.vdevs(VdevClass::Storage).next()?;
        let mut vdev = top;
        while matches!(vdev.vdev_type.as_str(), "replacing" | "spare")
            && let Some(first) = vdev.children.first()
        {
            vdev = first;
        }
        let parity = match vdev.vdev_type.as_str() {
            "mirror" => 1,
            _ => vdev.nparity.unwrap_or(0),
        };
        Some(Geometry {
            kind: &vdev.vdev_type,
            parity,
            width: vdev.children.len(),
        })
    }
}

fn check_layouts(pool: &str, vdevs: &PoolVdevs<'_>) -> Result<(), Error> {
    let refuse = |class, index, reason| refuse(pool, class, index, reason);
    let tops = [
        (VdevClass::Storage, &vdevs.storage),
        (VdevClass::Log, &vdevs.log),
        (VdevClass::Special, &vdevs.special),
        (VdevClass::Dedup, &vdevs.dedup),
    ];
    for (class, specs) in tops {
        for (index, spec) in specs.iter().enumerate() {
            if spec.devices().iter().any(|device| device.path().contains('\0')) {
                return Err(refuse(class, index, VdevRefusal::NulInPath));
            }
            if let VdevSpec::DRaid {
                parity,
                data,
                spares,
                devices,
            } = spec
            {
                draid_layout(parity.level(), *data, *spares, devices.len() as u64)
                    .map_err(|reason| refuse(class, index, reason))?;
            }
        }
    }
    for (class, devices) in [(VdevClass::Cache, &vdevs.cache), (VdevClass::Spare, &vdevs.spares)] {
        if let Some(index) = devices.iter().position(|device| device.path().contains('\0')) {
            return Err(refuse(class, index, VdevRefusal::NulInPath));
        }
    }
    Ok(())
}

fn check_structure(pool: &str, vdevs: &PoolVdevs<'_>) -> Result<(), Error> {
    let refuse = |class, index, reason| refuse(pool, class, index, reason);
    if let Some(index) = vdevs
        .log
        .iter()
        .position(|spec| !matches!(spec, VdevSpec::Device(_) | VdevSpec::Mirror(_)))
    {
        return Err(refuse(VdevClass::Log, index, VdevRefusal::NotDeviceOrMirror));
    }
    for (class, specs) in [(VdevClass::Special, &vdevs.special), (VdevClass::Dedup, &vdevs.dedup)] {
        if let Some(index) = specs.iter().position(|spec| matches!(spec, VdevSpec::DRaid { .. })) {
            return Err(refuse(class, index, VdevRefusal::DRaid));
        }
    }
    Ok(())
}

/// truenas_pylibzfs's width policy, which it checks on the first storage vdev alone (`validate_storage_widths`).
fn check_first_width(pool: &str, first: &VdevSpec<'_>) -> Result<(), Error> {
    let most = match first {
        VdevSpec::Mirror(_) => Some(MAX_MIRROR_WIDTH),
        VdevSpec::RaidZ { .. } => Some(MAX_RAIDZ_WIDTH),
        _ => None,
    };
    match most.filter(|&most| first.devices().len() as u64 > most) {
        Some(most) => Err(refuse(
            pool,
            VdevClass::Storage,
            0,
            VdevRefusal::TooManyDevices { most },
        )),
        None => Ok(()),
    }
}

fn check_redundancy(pool: &str, vdevs: &PoolVdevs<'_>, parity: u64) -> Result<(), Error> {
    if parity >= 1 {
        for (class, specs) in [(VdevClass::Special, &vdevs.special), (VdevClass::Dedup, &vdevs.dedup)] {
            if let Some(index) = specs.iter().position(|spec| spec.redundancy() == 0) {
                return Err(refuse(pool, class, index, VdevRefusal::NoRedundancy));
            }
        }
    }
    Ok(())
}

pub(crate) fn widest_for_attach(top: &Vdev) -> Option<u64> {
    let most = match top.vdev_type.as_str() {
        "mirror" => MAX_MIRROR_WIDTH,
        "raidz" => MAX_RAIDZ_WIDTH,
        _ => return None,
    };
    (top.children.len() as u64 >= most).then_some(most)
}

/// The vdev tree of a new pool, as truenas_pylibzfs builds it (`build_pool_root_nvlist`).
pub(crate) fn new_vdev_tree(vdevs: &PoolVdevs<'_>, ashift: u64) -> NvList {
    let mut children = Vec::new();
    for spec in &vdevs.storage {
        children.push(top_vdev(spec, ashift));
    }
    for (bias, specs) in [
        ("log", &vdevs.log),
        ("special", &vdevs.special),
        ("dedup", &vdevs.dedup),
    ] {
        for spec in specs {
            let mut vdev = top_vdev(spec, ashift);
            if bias == "log" {
                vdev.push("is_log", 1u64).expect("a short name");
            }
            vdev.push_string("alloc_bias", bias).expect("a short name");
            children.push(vdev);
        }
    }
    let mut root = NvList::new();
    root.push_string("type", "root").expect("a short name");
    root.push("children", NvValue::NvlistArray(children))
        .expect("a short name");
    for (name, devices) in [("spares", &vdevs.spares), ("l2cache", &vdevs.cache)] {
        if !devices.is_empty() {
            let leaves = devices.iter().map(|&device| leaf_vdev(device, ashift)).collect();
            root.push(name, NvValue::NvlistArray(leaves)).expect("a short name");
        }
    }
    root
}

fn top_vdev(spec: &VdevSpec<'_>, ashift: u64) -> NvList {
    let mut vdev = match spec {
        VdevSpec::Device(device) => return leaf_vdev(*device, ashift),
        VdevSpec::Mirror(_) => typed("mirror"),
        VdevSpec::RaidZ { parity, .. } => {
            let mut vdev = typed("raidz");
            vdev.push("nparity", parity.level()).expect("a short name");
            vdev
        }
        VdevSpec::DRaid {
            parity,
            data,
            spares,
            devices,
        } => {
            let layout =
                draid_layout(parity.level(), *data, *spares, devices.len() as u64).expect("a layout checked before");
            let mut vdev = typed("draid");
            vdev.push("nparity", parity.level()).expect("a short name");
            vdev.push("draid_ndata", layout.data).expect("a short name");
            vdev.push("draid_nspares", layout.spares).expect("a short name");
            vdev.push("draid_ngroups", layout.groups).expect("a short name");
            vdev
        }
    };
    let leaves = spec.devices().iter().map(|&device| leaf_vdev(device, ashift)).collect();
    vdev.push("children", NvValue::NvlistArray(leaves))
        .expect("a short name");
    vdev
}

fn typed(kind: &str) -> NvList {
    let mut vdev = NvList::new();
    vdev.push_string("type", kind).expect("a short name");
    vdev
}

pub(crate) fn leaf_vdev(device: Device<'_>, ashift: u64) -> NvList {
    let mut vdev = typed(match device {
        Device::Disk(_) => "disk",
        Device::File(_) => "file",
    });
    vdev.push_string("path", device.path())
        .expect("a path checked for NUL bytes");
    if let Device::Disk(path) = device {
        vdev.push("whole_disk", u64::from(whole_disk(path)))
            .expect("a short name");
    }
    if ashift != 0 {
        vdev.push("ashift", ashift).expect("a short name");
    }
    vdev
}

/// Whether `path` is a whole disk, as `zfs_dev_is_whole_disk` decides it
/// (`lib/libzutil/os/linux/zutil_device_path_os.c`).
fn whole_disk(path: &str) -> bool {
    let Ok(stat) = statx(AT_FDCWD, path, AtFlags::empty(), StatxMask::TYPE) else {
        return false;
    };
    if !is_block_device(&stat) {
        return false;
    }
    let raw = stat.raw();
    kernel_name(raw.stx_rdev_major, raw.stx_rdev_minor).is_some_and(|name| whole_disk_name(&name))
}

fn kernel_name(major: u32, minor: u32) -> Option<String> {
    let uevent = block_attribute(major, minor, "uevent").ok()?;
    uevent
        .lines()
        .find_map(|line| line.strip_prefix("DEVNAME="))
        .map(str::to_owned)
}

/// Reads an attribute of a block device from sysfs.
pub(crate) fn block_attribute(major: u32, minor: u32, name: &str) -> io::Result<String> {
    let sys = openat2(
        AT_FDCWD,
        "/sys",
        OpenHow::new()
            .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?;
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_MAGICLINKS | ResolveFlag::RESOLVE_NO_XDEV);
    let file = openat2(sys.as_fd(), format!("dev/block/{major}:{minor}/{name}").as_str(), how)?;
    let mut text = String::new();
    File::from(file).read_to_string(&mut text)?;
    Ok(text)
}

/// Whether libefi labels a block device of the kernel name `name` as a whole disk (`efi_get_info` and
/// `efi_alloc_and_init`, `lib/libefi/rdwr_efi.c`).
pub(crate) fn whole_disk_name(name: &str) -> bool {
    fn digits(text: &str) -> (&str, &str) {
        text.split_at(text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len()))
    }
    fn zero(number: &str) -> bool {
        number.bytes().all(|b| b == b'0')
    }
    fn unit_unpartitioned(rest: &str) -> bool {
        let (unit, rest) = digits(rest);
        !unit.is_empty() && rest.strip_prefix('p').is_none_or(|rest| zero(digits(rest).0))
    }
    if ["sd", "hd", "vd", "xvd"].iter().any(|kind| name.starts_with(kind)) {
        return zero(digits(name.trim_start_matches(|c: char| c.is_ascii_alphabetic())).0);
    }
    if let Some(rest) = name.strip_prefix("md").or_else(|| name.strip_prefix("zd")) {
        return unit_unpartitioned(rest);
    }
    if let Some(rest) = name.strip_prefix("nvme") {
        let (controller, rest) = digits(rest);
        return !controller.is_empty() && rest.strip_prefix('n').is_some_and(unit_unpartitioned);
    }
    false
}

#[cfg(test)]
mod tests;
