// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::time::{SystemTime, UNIX_EPOCH};

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::{
    DdtPruneArgs, Errno, PoolScrubArgs, PoolSetPropsArgs, PoolSyncArgs, PoolTrimArgs, VdevOfflineArgs, VdevOnlineArgs,
    WaitArgs,
};

use crate::error::Error;
use crate::features::{FeatureFlags, features};
use crate::pool::SPA_VERSION_FEATURES;
use crate::pool::config::{ActionState, PoolConfig, RebuildState, ScanFunc, ScanState, Vdev, VdevState, VdevStats};
use crate::pool::naming::VdevNameArgs;
use crate::pool::set::compatible_features;
use crate::pool::topology::{DeviceRefusal, device_refused, find_in_tree, find_not_spare};
use crate::pool::vdevs::{PoolRefusal, pool_refused};
use crate::props::PoolProp;
use crate::props::set::refused;
use crate::zfs::Zfs;

const ZFS_ONLINE_EXPAND: u64 = 0x8;
const POOL_SCAN_NONE: u64 = 0;
const POOL_SCAN_SCRUB: u64 = 1;
const POOL_SCAN_RESILVER: u64 = 2;
const POOL_SCAN_ERRORSCRUB: u64 = 3;
const POOL_SCRUB_NORMAL: u64 = 0;
const POOL_SCRUB_PAUSE: u64 = 1;
const POOL_SCRUB_FROM_LAST_TXG: u64 = 2;
const POOL_TRIM_START: u64 = 0;
const POOL_TRIM_CANCEL: u64 = 1;
const POOL_TRIM_SUSPEND: u64 = 2;
const ZPOOL_PREFETCH_DDT: i32 = 1;
const ZPOOL_PREFETCH_BRT: i32 = 2;
const ZPOOL_DDT_PRUNE_AGE: i32 = 1;
const ZPOOL_DDT_PRUNE_PERCENTAGE: i32 = 2;
const SECONDS_PER_DAY: u64 = 86_400;

/// What [`Zfs::online_device`] brings online.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OnlineDeviceArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The device, [named as `zpool` names one](crate#naming-a-vdev).
    pub device: &'a str,
    /// Grows the device's top-level vdev to what its devices hold (`zpool online -e`). The disk's partitions are left
    /// as they are, as TrueNAS builds libzfs to leave them (`TRUENAS_SCALE_NEVER_WHOLEDISK`).
    pub expand: bool,
}

/// What [`Zfs::offline_device`] takes offline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OfflineDeviceArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The device, [named as `zpool` names one](crate#naming-a-vdev).
    pub device: &'a str,
    /// Brings the device back online when the pool is next imported (`zpool offline -t`).
    pub temporary: bool,
}

/// What [`Zfs::clear_pool_errors`] clears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClearPoolErrorsArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The device whose errors to clear, [named as `zpool` names one](crate#naming-a-vdev), or `None` for
    /// every device of the pool.
    pub device: Option<&'a str>,
}

/// What [`Zfs::scan_pool`] starts or stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum PoolScan {
    /// Scrubs the pool, or resumes the scrub that is paused (`zpool scrub`).
    Scrub,
    /// Scrubs what was written since the last scrub ended (`zpool scrub -C`).
    ScrubFromLastTxg,
    /// Scrubs the blocks of the pool's error log, or resumes the error scrub that is paused (`zpool scrub -e`). A
    /// pool whose log is empty has nothing to scrub.
    ErrorScrub,
    /// Pauses the scrub or error scrub that is running (`zpool scrub -p`), if there is one.
    Pause,
    /// Stops the scrub or error scrub that is running or paused (`zpool scrub -s`).
    Stop,
    /// Resilvers the devices that need it, and restarts the resilver that is running (`zpool resilver`). It needs
    /// the pool's `resilver_defer` feature.
    Resilver,
}

/// What [`Zfs::scan_pool`] asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanPoolArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// What to start or stop.
    pub scan: PoolScan,
}

/// What [`Zfs::trim_pool`] does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum PoolTrim {
    /// Trims the free space of each device, from where its trim stopped if it is suspended and otherwise all of it
    /// (`zpool trim`).
    Start {
        /// The most bytes to trim each second on each device (`zpool trim -r`), or `0` for no limit. A suspended trim
        /// that goes on with `0` keeps the limit it had.
        rate: u64,
        /// Has each device erase what it trims, which few devices support (`zpool trim -d`). A suspended trim that
        /// erased goes on erasing without this.
        secure: bool,
    },
    /// Suspends the trims that are running (`zpool trim -s`).
    Suspend,
    /// Cancels the trims that are running or suspended (`zpool trim -c`).
    Cancel,
}

impl PoolTrim {
    /// The leaves of a whole pool that it takes, each with its path and GUID. A start takes the devices that are not
    /// open too, so that it fails for them as `zpool trim` does.
    fn leaves(self, config: &PoolConfig) -> Vec<(String, u64)> {
        let takes = |stats: &VdevStats| match self {
            Self::Start { secure, .. } => {
                secure || !stats.trim_notsup || !matches!(stats.state, VdevState::Healthy | VdevState::Degraded)
            }
            Self::Suspend => stats.trim_state == ActionState::Active,
            Self::Cancel => matches!(stats.trim_state, ActionState::Active | ActionState::Suspended),
        };
        let full_path = VdevNameArgs {
            full_path: true,
            follow_links: false,
        };
        config
            .vdev_tree
            .iter()
            .filter(|vdev| vdev.is_leaf() && !matches!(vdev.vdev_type.as_str(), "hole" | "indirect"))
            .filter(|leaf| leaf.stats.as_ref().is_none_or(takes))
            .map(|leaf| (leaf.name(&full_path), leaf.guid))
            .collect()
    }
}

/// What [`Zfs::trim_pool`] trims.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrimPoolArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The devices, [named as `zpool` names one](crate#naming-a-vdev), or none for the whole pool.
    pub devices: &'a [&'a str],
    /// What to do.
    pub trim: PoolTrim,
}

/// The activity that [`Zfs::wait_for_activity`] waits for (`zpool_wait_activity_t`, `include/sys/fs/zfs.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum WaitActivity {
    /// The discard of the pool's checkpoint.
    CheckpointDiscard,
    /// The freeing of what destroyed resources held.
    Free,
    /// The initializing of the vdev with the GUID, or of every vdev.
    Initialize(Option<u64>),
    /// The replacing of devices.
    Replace,
    /// The removal of a vdev.
    Remove,
    /// A resilver.
    Resilver,
    /// A scrub.
    Scrub,
    /// The trimming of the vdev with the GUID, or of every vdev.
    Trim(Option<u64>),
    /// The expansion of a raidz.
    RaidzExpand,
}

impl WaitActivity {
    fn code(self) -> (i32, Option<u64>) {
        match self {
            Self::CheckpointDiscard => (0, None),
            Self::Free => (1, None),
            Self::Initialize(guid) => (2, guid),
            Self::Replace => (3, None),
            Self::Remove => (4, None),
            Self::Resilver => (5, None),
            Self::Scrub => (6, None),
            Self::Trim(guid) => (7, guid),
            Self::RaidzExpand => (8, None),
        }
    }
}

/// What [`Zfs::wait_for_activity`] waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitForActivityArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The activity.
    pub activity: WaitActivity,
}

/// Which unique entries [`Zfs::prune_dedup_table`] prunes, the oldest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DedupPrune {
    /// A percentage of them, from 1 to 100 (`zpool ddtprune -p`).
    Percentage(u8),
    /// Those older than a number of days, at least 1 (`zpool ddtprune -d`).
    OlderThanDays(u64),
}

/// What [`Zfs::prune_dedup_table`] prunes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PruneDedupTableArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The entries.
    pub prune: DedupPrune,
}

/// What [`Zfs::upgrade_pool`] upgrades.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UpgradePoolArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// Whether the upgrade is only worked out, with nothing changed or logged.
    pub dry_run: bool,
}

/// What [`Zfs::upgrade_pool`] did, or would do with [`UpgradePoolArgs::dry_run`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PoolUpgrade {
    /// Whether the pool moves from a version before feature flags to them.
    pub feature_flags: bool,
    /// The features enabled, in the order they are enabled.
    pub features: Vec<&'static str>,
}

impl PoolUpgrade {
    /// Whether there is nothing to upgrade, so that the pool is as `zpool upgrade` leaves it.
    pub fn is_empty(&self) -> bool {
        !self.feature_flags && self.features.is_empty()
    }
}

/// What keeps the kernel from starting, pausing or stopping a scan of the pool.
fn scan_in_the_way(config: &PoolConfig) -> Option<PoolRefusal> {
    if let Some(scan) = &config.scan {
        if scan.state == ScanState::Scanning {
            return Some(match (scan.func, scan.pass_scrub_pause) {
                (ScanFunc::Resilver, _) => PoolRefusal::Resilvering,
                (_, 0) => PoolRefusal::Scrubbing,
                _ => PoolRefusal::ScrubPaused,
            });
        }
        if scan.error_scrub_state == ScanState::ErrorScrubbing {
            return Some(match scan.pass_error_scrub_pause {
                0 => PoolRefusal::ErrorScrubbing,
                _ => PoolRefusal::ErrorScrubPaused,
            });
        }
    }
    let rebuilds = |vdev: &Vdev| {
        let state = vdev.rebuild.as_ref().map(|rebuild| rebuild.state);
        state == Some(RebuildState::Active)
    };
    let rebuilding = config.vdev_tree.children.iter().any(rebuilds);
    rebuilding.then_some(PoolRefusal::Rebuilding)
}

impl Zfs {
    /// Brings a device online, and returns the state it is in then, which is [`VdevState::Healthy`] unless the
    /// device is missing or damaged.
    ///
    /// # Errors
    ///
    /// [`Error::DeviceRefused`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `EINVAL`
    /// for a device split from the pool into another.
    pub fn online_device(&self, args: &OnlineDeviceArgs<'_>) -> Result<VdevState, Error> {
        let pool = args.pool;
        let config = self.pool_config(pool)?;
        let found = find_not_spare(pool, &config, args.device)?;
        if found.cache
            && found.vdev.path.is_some()
            && (args.expand || self.pool_properties(pool)?.number(PoolProp::Autoexpand) == Some(1))
        {
            return Err(device_refused(pool, args.device, DeviceRefusal::CacheExpand));
        }
        let online = VdevOnlineArgs {
            pool,
            guid: found.vdev.guid,
            flags: if args.expand { ZFS_ONLINE_EXPAND } else { 0 },
        };
        let state = self
            .device()
            .vdev_online(&online)
            .map_err(|e| self.pool_error(pool, e))?;
        self.log(|| {
            format!(
                "zpool online{} {pool} {}",
                if args.expand { " -e" } else { "" },
                args.device
            )
        })?;
        Ok(VdevState::from_code(state))
    }

    /// Takes a device offline.
    ///
    /// # Errors
    ///
    /// [`Error::DeviceRefused`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `EBUSY` for
    /// a device whose vdev would be left without valid data, `EEXIST` for a log device whose records are not yet
    /// replayed, `ENOTSUP` for an interior vdev or a dRAID's distributed spare, and `ZFS_ERR_CHECKPOINT_EXISTS`.
    pub fn offline_device(&self, args: &OfflineDeviceArgs<'_>) -> Result<(), Error> {
        let pool = args.pool;
        let config = self.pool_config(pool)?;
        let found = find_not_spare(pool, &config, args.device)?;
        self.device()
            .vdev_offline(&VdevOfflineArgs {
                pool,
                guid: found.vdev.guid,
                temporary: args.temporary,
            })
            .map_err(|e| self.pool_error(pool, e))?;
        let flag = if args.temporary { " -t" } else { "" };
        self.log(|| format!("zpool offline{flag} {pool} {}", args.device))
    }

    /// Clears the error counts of a pool's devices, or of one, brings back online the devices that faulted for
    /// errors, and resumes a suspended pool, without rewinding it, as truenas_pylibzfs's `clear` does. With a device
    /// it reads the configuration, which can block while the pool is suspended, and without one it does not.
    ///
    /// # Errors
    ///
    /// [`Error::DeviceRefused`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `EIO` for a
    /// pool whose devices still fail, and `EREMOTEIO` for a multihost pool that another host imported.
    pub fn clear_pool_errors(&self, args: &ClearPoolErrorsArgs<'_>) -> Result<(), Error> {
        let pool = args.pool;
        let guid = match args.device {
            None => 0,
            Some(device) => {
                let config = self.pool_config(pool)?;
                find_not_spare(pool, &config, device)?.vdev.guid
            }
        };
        self.device().clear(pool, guid).map_err(|e| self.pool_error(pool, e))?;
        let device = args.device.map(|device| format!(" {device}"));
        self.log(|| format!("zpool clear {pool}{}", device.unwrap_or_default()))
    }

    /// Starts or stops a scrub or resilver. As libzfs does, it takes an error scrub of a pool with an empty error log,
    /// and a pause with no scrub running, as done, and logs nothing for them, since nothing was done.
    ///
    /// # Errors
    ///
    /// [`Error::PoolRefused`] with what the pool was doing when the kernel refused the scan:
    /// [`PoolRefusal::Scrubbing`], [`PoolRefusal::ScrubPaused`], [`PoolRefusal::ErrorScrubbing`],
    /// [`PoolRefusal::ErrorScrubPaused`], [`PoolRefusal::Resilvering`] or [`PoolRefusal::Rebuilding`]. It is
    /// [`PoolRefusal::NotScrubbing`] for a stop with nothing to stop, and [`PoolRefusal::NeedsFeature`] for a
    /// resilver without `resilver_defer` and an error scrub without `head_errlog`. [`Error::NoSuchPool`].
    /// [`Error::Ioctl`] with the kernel's error, which is `EBUSY` when what stood in the way has ended since.
    pub fn scan_pool(&self, args: &ScanPoolArgs<'_>) -> Result<(), Error> {
        let pool = args.pool;
        let (func, command, line) = match args.scan {
            PoolScan::Scrub => (POOL_SCAN_SCRUB, POOL_SCRUB_NORMAL, "scrub"),
            PoolScan::ScrubFromLastTxg => (POOL_SCAN_SCRUB, POOL_SCRUB_FROM_LAST_TXG, "scrub -C"),
            PoolScan::ErrorScrub => (POOL_SCAN_ERRORSCRUB, POOL_SCRUB_NORMAL, "scrub -e"),
            PoolScan::Pause => (POOL_SCAN_SCRUB, POOL_SCRUB_PAUSE, "scrub -p"),
            PoolScan::Stop => (POOL_SCAN_NONE, POOL_SCRUB_NORMAL, "scrub -s"),
            PoolScan::Resilver => (POOL_SCAN_RESILVER, POOL_SCRUB_NORMAL, "resilver"),
        };
        let scrub = PoolScrubArgs {
            pool,
            func,
            command,
            date_start: None,
            date_end: None,
        };
        match self.device().pool_scrub(&scrub) {
            Ok(()) => self.log(|| format!("zpool {line} {pool}")),
            Err(e) => match (self.pool_error(pool, e), args.scan) {
                (Error::Ioctl(e), PoolScan::Scrub | PoolScan::ErrorScrub) if e.errno() == Some(Errno::ECANCELED) => {
                    Ok(())
                }
                (Error::Ioctl(e), PoolScan::Pause) if e.errno() == Some(Errno::ENOENT) => Ok(()),
                (e, scan) => Err(self.scan_refused(pool, scan, e)),
            },
        }
    }

    fn scan_refused(&self, pool: &str, scan: PoolScan, error: Error) -> Error {
        let Error::Ioctl(e) = &error else {
            return error;
        };
        let reason = match (e.errno(), scan) {
            (Some(Errno::EBUSY), _) => self.pool_config(pool).ok().as_ref().and_then(scan_in_the_way),
            (Some(Errno::ENOENT), PoolScan::Stop) => Some(PoolRefusal::NotScrubbing),
            (Some(Errno::ENOTSUP), PoolScan::Resilver) => Some(PoolRefusal::NeedsFeature("resilver_defer")),
            (Some(Errno::ENOTSUP), PoolScan::ErrorScrub) => Some(PoolRefusal::NeedsFeature("head_errlog")),
            _ => None,
        };
        reason.map_or(error, |reason| pool_refused(pool, reason))
    }

    /// Starts, suspends or cancels the trims of a pool's devices. A trim that it starts runs on after the call returns.
    /// [`VdevStats`](crate::VdevStats) says how far it got, and [`WaitActivity::Trim`] waits for it to end.
    ///
    /// For a whole pool, a start passes over the devices that do not support trimming, unless it is to erase, and a
    /// suspend or cancel passes over those with no trim to stop. The `zpool trim` of ZFS 2.4 does the other devices
    /// too, but fails for each of these.
    ///
    /// # Errors
    ///
    /// [`Error::PoolRefused`] with [`PoolRefusal::NoTrimSupport`] or [`PoolRefusal::NotTrimming`] for a whole pool with
    /// no device left. [`Error::DeviceRefused`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with
    /// [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) naming each device that the kernel failed, while the
    /// others did as asked: `EBUSY` for a start of one that is being trimmed or whose vdev is being removed or
    /// expanded, `ENOTSUP` for one that cannot trim, or with `secure` cannot erase, `ESRCH` for one with no trim to
    /// stop, `EROFS` for one that is offline or faulted, and `EINVAL` for a vdev that is not a device.
    pub fn trim_pool(&self, args: &TrimPoolArgs<'_>) -> Result<(), Error> {
        let pool = args.pool;
        let config = self.pool_config(pool)?;
        let mut leaves = Vec::new();
        for device in args.devices {
            let guid = find_in_tree(pool, &config, device)?.vdev.guid;
            if leaves.iter().all(|&(_, other)| other != guid) {
                leaves.push(((*device).to_owned(), guid));
            }
        }
        if args.devices.is_empty() {
            leaves = args.trim.leaves(&config);
        }
        let (command, rate, secure, flag, none) = match args.trim {
            PoolTrim::Start { rate, secure } => {
                let flag = if secure { " -d" } else { "" };
                (POOL_TRIM_START, rate, secure, flag, PoolRefusal::NoTrimSupport)
            }
            PoolTrim::Suspend => (POOL_TRIM_SUSPEND, 0, false, " -s", PoolRefusal::NotTrimming),
            PoolTrim::Cancel => (POOL_TRIM_CANCEL, 0, false, " -c", PoolRefusal::NotTrimming),
        };
        if leaves.is_empty() {
            return Err(pool_refused(pool, none));
        }
        let vdevs: Vec<(&str, u64)> = leaves.iter().map(|(name, guid)| (name.as_str(), *guid)).collect();
        let trim = PoolTrimArgs {
            pool,
            command,
            vdevs: &vdevs,
            rate,
            secure,
        };
        self.device().pool_trim(&trim).map_err(|mut e| {
            if let truenas_zfs_ioctl::Error::ItemsFailed { failed, .. } = &mut e {
                for (item, _) in failed {
                    if let Some((name, _)) = leaves.iter().find(|(_, guid)| guid.to_string() == *item) {
                        item.clone_from(name);
                    }
                }
            }
            self.pool_error(pool, e)
        })?;
        self.log(|| {
            let rate = if rate == 0 {
                String::new()
            } else {
                format!(" -r {rate}")
            };
            let words = [&[pool], args.devices].concat().join(" ");
            format!("zpool trim{flag}{rate} {words}")
        })
    }

    /// Waits until the pool has written out what it holds in memory (`zpool sync`).
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `EAGAIN` for a suspended pool and
    /// `EROFS` for one imported read-only.
    pub fn sync_pool(&self, pool: &str) -> Result<(), Error> {
        self.device()
            .pool_sync(&PoolSyncArgs { pool, force: false })
            .map_err(|e| self.pool_error(pool, e))
    }

    /// Waits until the activity has ended, and returns whether there was one to wait for. An export of the pool ends
    /// the wait too. A signal that reaches the thread does not, and the kernel is asked to wait again, as
    /// truenas_pylibzfs's `wait` asks it. A signal interrupts only a wait for an activity that was there
    /// (`spa_wait_common`, `module/zfs/spa.c`), so the answer is then `true`, even if the activity has ended since.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `EINVAL` for a GUID of no vdev of the
    /// pool.
    pub fn wait_for_activity(&self, args: &WaitForActivityArgs<'_>) -> Result<bool, Error> {
        let (activity, tag) = args.activity.code();
        let wait = WaitArgs {
            pool: args.pool,
            activity,
            tag,
        };
        let mut interrupted = false;
        loop {
            match self.device().wait(&wait) {
                Ok(waited) => return Ok(waited || interrupted),
                Err(e) if e.errno() == Some(Errno::EINTR) => interrupted = true,
                Err(e) => return Err(self.pool_error(args.pool, e)),
            }
        }
    }

    /// Reads the pool's dedup table and then its block reference table into the ARC, as truenas_pylibzfs's
    /// `prefetch` does.
    ///
    /// # Errors
    ///
    /// [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error, such as `EAGAIN` for a suspended pool.
    pub fn prefetch_pool(&self, pool: &str) -> Result<(), Error> {
        for kind in [ZPOOL_PREFETCH_DDT, ZPOOL_PREFETCH_BRT] {
            self.device()
                .pool_prefetch(pool, kind)
                .map_err(|e| self.pool_error(pool, e))?;
        }
        self.log(|| format!("zpool prefetch {pool}"))
    }

    /// Removes the unique entries of a pool's dedup table, the oldest first, as `zpool ddtprune` does, with an age in
    /// days, where truenas_pylibzfs sends its days as the seconds the kernel takes.
    ///
    /// # Errors
    ///
    /// [`Error::PoolRefused`] with [`PoolRefusal::PruneAmount`]. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the
    /// kernel's error, such as `ENOTSUP` without the `fast_dedup` feature and `EALREADY` while another prune runs.
    pub fn prune_dedup_table(&self, args: &PruneDedupTableArgs<'_>) -> Result<(), Error> {
        let pool = args.pool;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        let (unit, amount, flag, count) = match args.prune {
            DedupPrune::Percentage(percent @ 1..=100) => {
                (ZPOOL_DDT_PRUNE_PERCENTAGE, u64::from(percent), "-p", u64::from(percent))
            }
            DedupPrune::OlderThanDays(days @ 1..) => match days.checked_mul(SECONDS_PER_DAY) {
                Some(seconds) if seconds < now => (ZPOOL_DDT_PRUNE_AGE, seconds, "-d", days),
                _ => return Err(pool_refused(pool, PoolRefusal::PruneAmount)),
            },
            _ => return Err(pool_refused(pool, PoolRefusal::PruneAmount)),
        };
        self.device()
            .ddt_prune(&DdtPruneArgs { pool, unit, amount })
            .map_err(|e| self.pool_error(pool, e))?;
        self.log(|| format!("zpool ddtprune {flag} {count} {pool}"))
    }

    /// Upgrades a pool from before feature flags to them, and enables each feature the module supports that the
    /// pool's `compatibility` allows, as `zpool upgrade` does, but those `zpool upgrade` leaves to be enabled by hand,
    /// such as `dynamic_gang_header`. truenas_pylibzfs's `upgrade` enables every feature the module supports. It
    /// returns what it upgraded, and with [`UpgradePoolArgs::dry_run`] what it would upgrade, which is nothing for a
    /// pool that is upgraded. Once it has upgraded anything, it logs `zpool upgrade <pool>` to the pool's history.
    ///
    /// Each feature is enabled on its own, in the order of [`features`], as `zpool upgrade` enables them. Features
    /// enabled together in one transaction would leave `vdev_zaps_v2` active, which `zpool upgrade` leaves enabled,
    /// and a pool with it active cannot be imported by software that lacks it. A call that fails part way leaves the
    /// features before the failure enabled.
    ///
    /// # Errors
    ///
    /// [`Error::PoolRefused`] with [`PoolRefusal::LegacyCompatibility`]. [`Error::PropertyRefused`] for a
    /// `compatibility` whose files cannot be read. [`Error::NoSuchPool`]. [`Error::Ioctl`] with the kernel's error.
    pub fn upgrade_pool(&self, args: &UpgradePoolArgs<'_>) -> Result<PoolUpgrade, Error> {
        let pool = args.pool;
        let config = self.pool_config(pool)?;
        let props = self.pool_properties(pool)?;
        let compatibility = props.string(PoolProp::Compatibility).unwrap_or("off");
        let allowed =
            compatible_features(compatibility).map_err(|reason| refused(PoolProp::Compatibility.name(), reason))?;
        if config.version < SPA_VERSION_FEATURES && compatibility == "legacy" {
            return Err(pool_refused(pool, PoolRefusal::LegacyCompatibility));
        }
        let supported = self.device().supported_pool_feature_guids().ok();
        let upgrade = PoolUpgrade {
            feature_flags: config.version < SPA_VERSION_FEATURES,
            features: features()
                .iter()
                .zip(allowed)
                .filter(|(feature, allowed)| {
                    *allowed
                        && !feature.flags.contains(FeatureFlags::NO_UPGRADE)
                        && supported
                            .as_deref()
                            .is_none_or(|guids| crate::features::supported(guids, feature.guid))
                        && !config.feature_stats.contains_key(feature.guid)
                })
                .map(|(feature, _)| feature.name)
                .collect(),
        };
        if args.dry_run || upgrade.is_empty() {
            return Ok(upgrade);
        }
        if upgrade.feature_flags {
            self.device()
                .pool_upgrade(pool, SPA_VERSION_FEATURES)
                .map_err(|e| self.pool_error(pool, e))?;
        }
        for name in &upgrade.features {
            let mut enable = NvList::new();
            enable.push(&format!("feature@{name}"), 0u64).expect("a short name");
            self.device()
                .pool_set_props(&PoolSetPropsArgs { pool, props: &enable })
                .map_err(|e| self.pool_error(pool, e))?;
        }
        self.log(|| format!("zpool upgrade {pool}"))?;
        Ok(upgrade)
    }
}

#[cfg(test)]
mod tests;
