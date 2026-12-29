// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

const SCAN_TYPE: &str = "scan_type";
const SCAN_COMMAND: &str = "scan_command";
const SCAN_DATE_START: &str = "scan_date_start";
const SCAN_DATE_END: &str = "scan_date_end";
const SYNC_FORCE: &str = "force";
const WAIT_ACTIVITY: &str = "wait_activity";
const WAIT_TAG: &str = "wait_tag";
const WAIT_WAITED: &str = "wait_waited";
const PREFETCH_TYPE: &str = "prefetch_type";
const TRIM_COMMAND: &str = "trim_command";
pub(crate) const TRIM_VDEVS: &str = "trim_vdevs";
const TRIM_RATE: &str = "trim_rate";
const TRIM_SECURE: &str = "trim_secure";
const DDT_PRUNE_UNIT: &str = "ddt_prune_unit";
const DDT_PRUNE_AMOUNT: &str = "ddt_prune_amount";
const ZPOOL_NO_REWIND: u64 = 1;

/// What [`ZfsDevice::pool_sync`] sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolSyncArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// Whether the kernel writes the pool's configuration to its vdevs too, even when nothing else changed.
    pub force: bool,
}

/// What [`ZfsDevice::pool_scrub`] sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolScrubArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The `pool_scan_func_t` (`include/sys/fs/zfs.h`): `0` stops the scan under way, `1` scrubs, `2` resilvers and
    /// `3` scrubs the blocks of the pool's error log.
    pub func: u64,
    /// The `pool_scrub_cmd_t`: `0` starts the scan, or resumes a paused scrub, `1` pauses the scrub under way, and
    /// `2` scrubs the blocks born since the last scrub ended.
    pub command: u64,
    /// The time, in seconds since the epoch, of the oldest blocks to scan, with `0` for no bound
    /// (`zfs_ioc_pool_scrub`, `module/zfs/zfs_ioctl.c`).
    pub date_start: Option<u64>,
    /// The time of the newest blocks to scan, with `0` for no bound.
    pub date_end: Option<u64>,
}

/// What [`ZfsDevice::pool_trim`] sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolTrimArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The `pool_trim_func_t` (`include/sys/fs/zfs.h`): `0` starts a trim or resumes a suspended one, `1` cancels it,
    /// and `2` suspends it.
    pub command: u64,
    /// The leaf vdevs, each with a name and its GUID. The kernel finds them by GUID, and only shows the name in the
    /// pool's internal history.
    pub vdevs: &'a [(&'a str, u64)],
    /// The most bytes to trim each second on each vdev, or `0` for no limit. A trim that is resumed with `0` keeps the
    /// limit it had (`vdev_trim_change_state`, `module/zfs/vdev_trim.c`).
    pub rate: u64,
    /// Whether the devices erase what they trim. A trim that erases still does when it is resumed without this.
    pub secure: bool,
}

/// What [`ZfsDevice::wait`] sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaitArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The `zpool_wait_activity_t` (`include/sys/fs/zfs.h`), such as `4` for a removal and `6` for a scrub.
    pub activity: i32,
    /// For an initialization or a trim, the GUID of the one leaf to wait for (`spa_wait_tag`, `module/zfs/spa.c`).
    pub tag: Option<u64>,
}

/// What [`ZfsDevice::ddt_prune`] sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DdtPruneArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The `zpool_ddt_prune_unit_t`: `1` prunes the entries older than `amount` seconds, and `2` prunes `amount`
    /// percent of them (`ddt_prune_unique_entries`, `module/zfs/ddt.c`).
    pub unit: i32,
    /// The age or the percentage.
    pub amount: u64,
}

impl ZfsDevice {
    /// Starts, stops, pauses or resumes a pool's scrub or resilver (`ZFS_IOC_POOL_SCRUB`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with the kernel's error (`spa_scan_range`, `module/zfs/spa.c`, and `dsl_scan`,
    /// `module/zfs/dsl_scan.c`), such as `EBUSY` for a scan already under way, a pause of a paused scrub, and a
    /// stop or pause during a resilver, `ENOENT` for no scan to stop or scrub to pause, `ECANCELED` for an error
    /// scrub of a pool whose error log is empty, and `ENOTSUP` for a date range on anything but a scrub, a resilver
    /// without the `resilver_defer` feature and an error scrub without `head_errlog`.
    pub fn pool_scrub(&self, args: &PoolScrubArgs<'_>) -> Result<(), Error> {
        let mut list = NvList::new();
        list.push(SCAN_TYPE, NvValue::Uint64(args.func)).expect("a short name");
        list.push(SCAN_COMMAND, NvValue::Uint64(args.command))
            .expect("a short name");
        if let Some(start) = args.date_start {
            list.push(SCAN_DATE_START, NvValue::Uint64(start))
                .expect("a short name");
        }
        if let Some(end) = args.date_end {
            list.push(SCAN_DATE_END, NvValue::Uint64(end)).expect("a short name");
        }
        self.kernel.new_style(Ioc::PoolScrub, args.pool, &list).map(drop)
    }

    /// Starts, resumes, suspends or cancels the trims of a pool's leaf vdevs (`ZFS_IOC_POOL_TRIM`), and returns once
    /// they have started or stopped. The kernel takes each vdev on its own, so those that fail do not keep the others
    /// from doing as asked (`spa_vdev_trim`, `module/zfs/spa.c`).
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] with the GUID, in decimal, of each vdev that failed: `ENODEV` for one that is not in the
    /// pool, `EINVAL` for one that is not a leaf, `EROFS` for one that cannot be written, such as one that is offline,
    /// `ENOTSUP` for a device that cannot trim, or with `secure` cannot erase, `EBUSY` for a start of one that is
    /// being trimmed or whose top-level vdev is being removed or expanded, and `ESRCH` for one with no trim to suspend
    /// or cancel. [`Error::Failed`] with `ENOENT` when no pool has the name, `EINVAL` for another command, `EAGAIN` for
    /// a suspended pool and `EROFS` for one imported read-only. [`Error::BadName`] for a name with a NUL.
    pub fn pool_trim(&self, args: &PoolTrimArgs<'_>) -> Result<(), Error> {
        let mut vdevs = NvList::new();
        for &(name, guid) in args.vdevs {
            vdevs
                .push(name, NvValue::Uint64(guid))
                .map_err(|_| Error::BadName(name.to_owned()))?;
        }
        let mut list = NvList::new();
        list.push(TRIM_COMMAND, NvValue::Uint64(args.command))
            .expect("a short name");
        list.push(TRIM_VDEVS, vdevs).expect("a short name");
        list.push(TRIM_RATE, NvValue::Uint64(args.rate)).expect("a short name");
        list.push(TRIM_SECURE, NvValue::BooleanValue(args.secure))
            .expect("a short name");
        self.kernel.new_style(Ioc::PoolTrim, args.pool, &list).map(drop)
    }

    /// Raises a pool's version to `version`, which needs to be at least the pool's own and one the module supports,
    /// such as `5000` for feature flags, and enables no feature (`ZFS_IOC_POOL_UPGRADE`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EINVAL` for a version that is older than the pool's or that the module does not
    /// support.
    pub fn pool_upgrade(&self, pool: &str, version: u64) -> Result<(), Error> {
        let ioc = Ioc::PoolUpgrade;
        let mut input = ZfsCmd::named(pool)?;
        input.zc_cookie = version;
        self.legacy(ioc, &input, &[]).map(drop)
    }

    /// Clears the error counts of a pool's vdevs, or of the one vdev whose GUID `guid` is, other than `0`, and
    /// resumes a suspended pool's I/O (`ZFS_IOC_CLEAR`). The pool is opened with `ZPOOL_NO_REWIND`, so it is never
    /// rewound to an earlier transaction group.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EIO` when no pool has the name or its I/O cannot resume, `ENODEV` for no vdev with
    /// the GUID, and `EREMOTEIO` for a suspended `multihost` pool that another host may have imported.
    pub fn clear(&self, pool: &str, guid: u64) -> Result<(), Error> {
        let ioc = Ioc::Clear;
        let mut input = ZfsCmd::named(pool)?;
        input.zc_guid = guid;
        input.zc_cookie = ZPOOL_NO_REWIND;
        self.legacy(ioc, &input, &[]).map(drop)
    }

    /// Waits until a pool has written its open transaction group (`ZFS_IOC_POOL_SYNC`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no pool has the name, `EAGAIN` for a suspended pool and `EROFS` for
    /// one imported read-only.
    pub fn pool_sync(&self, args: &PoolSyncArgs<'_>) -> Result<(), Error> {
        let mut list = NvList::new();
        list.push(SYNC_FORCE, NvValue::BooleanValue(args.force))
            .expect("a short name");
        self.kernel.new_style(Ioc::PoolSync, args.pool, &list).map(drop)
    }

    /// Waits until an activity of a pool is done, and returns whether there was one to wait for (`ZFS_IOC_WAIT`).
    /// An export of the pool ends the wait as though the activity were done (`spa_wait_common`, `module/zfs/spa.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no pool has the name, `EINVAL` for an activity out of range or a tag
    /// for one that takes none, and `EINTR` when a signal arrives.
    pub fn wait(&self, args: &WaitArgs<'_>) -> Result<bool, Error> {
        let ioc = Ioc::Wait;
        let mut list = NvList::new();
        list.push(WAIT_ACTIVITY, NvValue::Int32(args.activity))
            .expect("a short name");
        if let Some(tag) = args.tag {
            list.push(WAIT_TAG, NvValue::Uint64(tag)).expect("a short name");
        }
        let out = self.kernel.new_style(ioc, args.pool, &list)?;
        out.lookup::<bool>(WAIT_WAITED).map_err(|_| Error::BadReply {
            ioc,
            what: "no wait_waited",
        })
    }

    /// Reads a pool's metadata of one kind into the ARC (`ZFS_IOC_POOL_PREFETCH`): `kind` is the
    /// `zpool_prefetch_type_t`, `1` for the dedup tables and `2` for the block cloning table.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EINVAL` for another kind, and `ENOENT` when no pool has the name.
    pub fn pool_prefetch(&self, pool: &str, kind: i32) -> Result<(), Error> {
        let mut list = NvList::new();
        list.push(PREFETCH_TYPE, NvValue::Int32(kind)).expect("a short name");
        self.kernel.new_style(Ioc::PoolPrefetch, pool, &list).map(drop)
    }

    /// Removes entries that are referenced once from a pool's dedup tables (`ZFS_IOC_DDT_PRUNE`).
    ///
    /// The kernel marks a prune under way before it checks the unit and the age, and an `EINVAL` for either leaves
    /// the mark, so that each later prune of the pool fails with `EALREADY` until it is imported again
    /// (`ddt_prune_unique_entries`, `module/zfs/ddt.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOTSUP` for a pool without the `fast_dedup` feature, `EALREADY` while a prune is
    /// under way, and `EINVAL` for another unit or an age that reaches back past the epoch.
    pub fn ddt_prune(&self, args: &DdtPruneArgs<'_>) -> Result<(), Error> {
        let mut list = NvList::new();
        list.push(DDT_PRUNE_UNIT, NvValue::Int32(args.unit))
            .expect("a short name");
        list.push(DDT_PRUNE_AMOUNT, NvValue::Uint64(args.amount))
            .expect("a short name");
        self.kernel.new_style(Ioc::DdtPrune, args.pool, &list).map(drop)
    }
}

#[cfg(test)]
mod tests;
