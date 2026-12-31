// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Setting the properties of pools, and scrubbing, trimming, clearing and upgrading them.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{
    ClearPoolErrorsArgs, DedupPrune, OfflineDeviceArgs, OnlineDeviceArgs, PoolScan, PoolTrim, PoolUpgrade,
    PruneDedupTableArgs, ScanPoolArgs, SetPoolPropertiesArgs, TrimPoolArgs, UpgradePoolArgs, WaitActivity,
    WaitForActivityArgs,
};

use crate::block::Arena;
use crate::call::{Fail, answer, report, status};
use crate::give::{Give, give};
use crate::handle::{library, rlibzfs};
use crate::props::rlibzfs_new_prop;
use crate::take::{self, arg, choice, listed, take};
use crate::vdev::rlibzfs_vdev_state;

/// What `rlibzfs_set_pool_properties()` sets.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_set_pool_properties_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The properties to set. A property that is given twice takes its last value.
    pub props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_props: usize,
    /// The names of features to enable, such as `zstd_compress`.
    pub features: *const *const c_char,
    /// How many there are.
    pub num_features: usize,
}

unsafe fn setting<'a>(args: *const rlibzfs_set_pool_properties_args) -> Result<SetPoolPropertiesArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_set_pool_properties_args {
            pool,
            props,
            num_props,
            features,
            num_features,
        } = take::args(args);
        let mut args = SetPoolPropertiesArgs::new(arg!(pool));
        for (name, value) in arg!(props, num_props) {
            args.set(name, value)?;
        }
        for feature in arg!(features, num_features) {
            args.enable_feature(feature)?;
        }
        Ok(args)
    }
}

/// Sets properties of a pool and enables features, as `zpool set` does. All of them are set or none is, but a
/// `cachefile` that is given with others is set after them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_set_pool_properties(
    zfs: *const rlibzfs,
    args: *const rlibzfs_set_pool_properties_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.set_pool_properties(&setting(args)?)?) })
}

/// What `rlibzfs_online_device()` brings online.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_online_device_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The device. It has to be given.
    pub device: *const c_char,
    /// Grows the top-level vdev of the device to what its devices hold, as `zpool online -e` does. The partitions of a
    /// disk are left as they are.
    pub expand: MaybeUninit<bool>,
}

/// Brings a device online, as `zpool online` does. `state` gets the state that it is in then, which is
/// `RLIBZFS_VDEV_STATE_HEALTHY` unless the device is missing or damaged.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_online_device(
    zfs: *const rlibzfs,
    args: *const rlibzfs_online_device_args,
    state: *mut MaybeUninit<rlibzfs_vdev_state>,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        answer(state, || {
            let args = take!(args, rlibzfs_online_device_args => OnlineDeviceArgs { pool, device, expand });
            Ok(library(zfs)?.online_device(&args)?.give(&mut Arena::default()))
        })
    }
}

/// What `rlibzfs_offline_device()` takes offline.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_offline_device_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The device. It has to be given.
    pub device: *const c_char,
    /// Lets the device come back online when the pool is next imported.
    pub temporary: MaybeUninit<bool>,
}

/// Takes a device offline, as `zpool offline` does. It fails with `EBUSY` for one that the pool needs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_offline_device(
    zfs: *const rlibzfs,
    args: *const rlibzfs_offline_device_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_offline_device_args => OfflineDeviceArgs { pool, device, temporary });
        Ok(library(zfs)?.offline_device(&args)?)
    })
}

/// What `rlibzfs_clear_pool_errors()` clears.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_clear_pool_errors_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The device, or NULL for every device of the pool. Finding one can block while the pool is suspended.
    pub device: *const c_char,
}

/// Clears the error counts of a pool's devices, brings those back online that faulted for errors, and resumes a
/// suspended pool, as `zpool clear` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_clear_pool_errors(
    zfs: *const rlibzfs,
    args: *const rlibzfs_clear_pool_errors_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_clear_pool_errors_args => ClearPoolErrorsArgs { pool, device });
        Ok(library(zfs)?.clear_pool_errors(&args)?)
    })
}

/// What `rlibzfs_scan_pool()` starts or stops.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_pool_scan {
    /// Starts a scrub, or resumes the one that is paused.
    RLIBZFS_POOL_SCAN_SCRUB = 1,
    /// Scrubs what was written since the last scrub ended.
    RLIBZFS_POOL_SCAN_SCRUB_FROM_LAST_TXG = 2,
    /// Scrubs the blocks in the error log, or resumes the error scrub that is paused.
    RLIBZFS_POOL_SCAN_ERROR_SCRUB = 3,
    /// Pauses the scrub or error scrub that is running, if there is one.
    RLIBZFS_POOL_SCAN_PAUSE = 4,
    /// Stops the scrub or error scrub that is running or paused.
    RLIBZFS_POOL_SCAN_STOP = 5,
    /// Resilvers the devices that need it, and starts a resilver that is running over again.
    RLIBZFS_POOL_SCAN_RESILVER = 6,
}

choice!(PoolScan => rlibzfs_pool_scan {
    Scrub: RLIBZFS_POOL_SCAN_SCRUB,
    ScrubFromLastTxg: RLIBZFS_POOL_SCAN_SCRUB_FROM_LAST_TXG,
    ErrorScrub: RLIBZFS_POOL_SCAN_ERROR_SCRUB,
    Pause: RLIBZFS_POOL_SCAN_PAUSE,
    Stop: RLIBZFS_POOL_SCAN_STOP,
    Resilver: RLIBZFS_POOL_SCAN_RESILVER,
});

/// What `rlibzfs_scan_pool()` scans.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_scan_pool_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// What to do. It has to be given.
    pub scan: MaybeUninit<rlibzfs_pool_scan>,
}

/// Starts or stops a scrub or resilver, as `zpool scrub` and `zpool resilver` do. What it starts goes on after the call
/// returns. When another scan or a rebuild is in the way, the code of the error says which, such as
/// `RLIBZFS_E_POOL_SCRUBBING`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_scan_pool(zfs: *const rlibzfs, args: *const rlibzfs_scan_pool_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_scan_pool_args => ScanPoolArgs { pool, scan });
        Ok(library(zfs)?.scan_pool(&args)?)
    })
}

/// What `rlibzfs_trim_pool()` does.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_pool_trim {
    /// Trims the free space of each device, from where its trim stopped if that is suspended.
    RLIBZFS_POOL_TRIM_START = 1,
    /// Suspends the trims that are running.
    RLIBZFS_POOL_TRIM_SUSPEND = 2,
    /// Cancels the trims that are running or suspended.
    RLIBZFS_POOL_TRIM_CANCEL = 3,
}

/// What `rlibzfs_trim_pool()` trims.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_trim_pool_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The devices, or none for the whole pool.
    pub devices: *const *const c_char,
    /// How many there are.
    pub num_devices: usize,
    /// What to do. It has to be given.
    pub trim: MaybeUninit<rlibzfs_pool_trim>,
    /// For a start only, the most bytes to trim each second on each device, or 0 for no limit. A suspended trim that
    /// goes on with 0 keeps the limit that it had.
    pub rate: u64,
    /// For a start only, has the devices erase what they trim, which few of them can.
    pub secure: MaybeUninit<bool>,
}

unsafe fn trimming<T>(
    args: *const rlibzfs_trim_pool_args,
    call: impl FnOnce(&TrimPoolArgs<'_>) -> Result<T, Fail>,
) -> Result<T, Fail> {
    use rlibzfs_pool_trim::*;
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_trim_pool_args {
            pool,
            devices,
            num_devices,
            trim,
            rate,
            secure,
        } = take::args(args);
        let devices: Vec<&str> = arg!(devices, num_devices);
        let secure = arg!(secure);
        let trims = [
            (RLIBZFS_POOL_TRIM_START, PoolTrim::Start { rate, secure }),
            (RLIBZFS_POOL_TRIM_SUSPEND, PoolTrim::Suspend),
            (RLIBZFS_POOL_TRIM_CANCEL, PoolTrim::Cancel),
        ];
        let trim = listed(trim, &trims).map_err(|fail| fail.at("trim"))?;
        if !matches!(trim, PoolTrim::Start { .. }) {
            for (field, given) in [("rate", rate != 0), ("secure", secure)] {
                if given {
                    return Err(Fail::argument("is given, but not to start a trim").at(field));
                }
            }
        }
        call(&TrimPoolArgs {
            pool: arg!(pool),
            devices: &devices,
            trim,
        })
    }
}

/// Starts, suspends or cancels the trims of a pool's devices, as `zpool trim` does. A trim that it starts goes on after
/// the call returns. When `failures` lists devices, the others did as asked.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_trim_pool(zfs: *const rlibzfs, args: *const rlibzfs_trim_pool_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let zfs = library(zfs)?;
        trimming(args, |args| Ok(zfs.trim_pool(args)?))
    })
}

/// Waits until a pool has written out what it holds in memory, as `zpool sync` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_sync_pool(zfs: *const rlibzfs, pool: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.sync_pool(arg!(pool))?) })
}

/// Something that goes on in a pool.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_wait_activity {
    /// The discard of the checkpoint.
    RLIBZFS_WAIT_ACTIVITY_CHECKPOINT_DISCARD = 1,
    /// The freeing of what destroyed resources held.
    RLIBZFS_WAIT_ACTIVITY_FREE = 2,
    /// The initializing of vdevs.
    RLIBZFS_WAIT_ACTIVITY_INITIALIZE = 3,
    /// The replacing of devices.
    RLIBZFS_WAIT_ACTIVITY_REPLACE = 4,
    /// The removal of a vdev.
    RLIBZFS_WAIT_ACTIVITY_REMOVE = 5,
    /// A resilver.
    RLIBZFS_WAIT_ACTIVITY_RESILVER = 6,
    /// A scrub.
    RLIBZFS_WAIT_ACTIVITY_SCRUB = 7,
    /// The trimming of vdevs.
    RLIBZFS_WAIT_ACTIVITY_TRIM = 8,
    /// The expansion of a RAID-Z.
    RLIBZFS_WAIT_ACTIVITY_RAIDZ_EXPAND = 9,
}

/// What `rlibzfs_wait_for_activity()` waits for.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_wait_for_activity_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The activity. It has to be given.
    pub activity: MaybeUninit<rlibzfs_wait_activity>,
    /// For initializing and trimming only, the GUID of the vdev, or 0 for every vdev.
    pub vdev_guid: u64,
}

unsafe fn waiting<'a>(args: *const rlibzfs_wait_for_activity_args) -> Result<WaitForActivityArgs<'a>, Fail> {
    use rlibzfs_wait_activity::*;
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_wait_for_activity_args {
            pool,
            activity,
            vdev_guid,
        } = take::args(args);
        let guid = arg!(vdev_guid);
        let activities = [
            (
                RLIBZFS_WAIT_ACTIVITY_CHECKPOINT_DISCARD,
                WaitActivity::CheckpointDiscard,
            ),
            (RLIBZFS_WAIT_ACTIVITY_FREE, WaitActivity::Free),
            (RLIBZFS_WAIT_ACTIVITY_INITIALIZE, WaitActivity::Initialize(guid)),
            (RLIBZFS_WAIT_ACTIVITY_REPLACE, WaitActivity::Replace),
            (RLIBZFS_WAIT_ACTIVITY_REMOVE, WaitActivity::Remove),
            (RLIBZFS_WAIT_ACTIVITY_RESILVER, WaitActivity::Resilver),
            (RLIBZFS_WAIT_ACTIVITY_SCRUB, WaitActivity::Scrub),
            (RLIBZFS_WAIT_ACTIVITY_TRIM, WaitActivity::Trim(guid)),
            (RLIBZFS_WAIT_ACTIVITY_RAIDZ_EXPAND, WaitActivity::RaidzExpand),
        ];
        let activity = listed(activity, &activities).map_err(|fail| fail.at("activity"))?;
        if guid.is_some() && !matches!(activity, WaitActivity::Initialize(_) | WaitActivity::Trim(_)) {
            return Err(Fail::argument("is given for an activity of the whole pool").at("vdev_guid"));
        }
        Ok(WaitForActivityArgs {
            pool: arg!(pool),
            activity,
        })
    }
}

/// Waits until an activity has ended, as `zpool wait` does. `waited` gets whether there was one to wait for. An export
/// of the pool ends the wait too, but a signal does not.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_wait_for_activity(
    zfs: *const rlibzfs,
    args: *const rlibzfs_wait_for_activity_args,
    waited: *mut bool,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe { answer(waited, || Ok(library(zfs)?.wait_for_activity(&waiting(args)?)?)) }
}

/// Reads the dedup table and the block reference table of a pool into the ARC, as `zpool prefetch` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_prefetch_pool(zfs: *const rlibzfs, pool: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.prefetch_pool(arg!(pool))?) })
}

/// What `rlibzfs_prune_dedup_table()` prunes, which is given in one of `percentage` and `older_than_days`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_prune_dedup_table_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The percentage of the unique entries to prune, the oldest first, from 1 to 100.
    pub percentage: u32,
    /// The age in days from which on a unique entry is pruned, at least 1.
    pub older_than_days: u64,
}

unsafe fn pruning<'a>(args: *const rlibzfs_prune_dedup_table_args) -> Result<PruneDedupTableArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_prune_dedup_table_args {
            pool,
            percentage,
            older_than_days,
        } = take::args(args);
        let prune = match (percentage, older_than_days) {
            (0, 0) => return Err(Fail::argument("is not given, and older_than_days is not either").at("percentage")),
            (0, days) => DedupPrune::OlderThanDays(days),
            (percentage, 0) => DedupPrune::Percentage(u8::try_from(percentage).unwrap_or(u8::MAX)),
            _ => return Err(Fail::argument("is given as well as percentage").at("older_than_days")),
        };
        Ok(PruneDedupTableArgs {
            pool: arg!(pool),
            prune,
        })
    }
}

/// Removes unique entries from the dedup table of a pool, as `zpool ddtprune` does. Their blocks stay, but no new write
/// is deduplicated against them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_prune_dedup_table(
    zfs: *const rlibzfs,
    args: *const rlibzfs_prune_dedup_table_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.prune_dedup_table(&pruning(args)?)?) })
}

/// What `rlibzfs_upgrade_pool()` upgrades.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_upgrade_pool_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// Only works out what there is to upgrade.
    pub dry_run: MaybeUninit<bool>,
}

/// What an upgrade changed in a pool, or would change. A pool that has nothing to upgrade has neither.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_pool_upgrade {
    /// Whether the pool moves from an old version to feature flags.
    pub feature_flags: bool,
    /// The names of the features that are enabled.
    pub features: *const *const c_char,
    /// How many there are.
    pub num_features: usize,
}

give!(PoolUpgrade => rlibzfs_pool_upgrade { feature_flags; features: num_features });

/// Enables every feature that the module supports and the `compatibility` property of the pool allows, as
/// `zpool upgrade` does. `upgrade` gets what changed. When it fails part of the way, the features before that stay
/// enabled.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_upgrade_pool(
    zfs: *const rlibzfs,
    args: *const rlibzfs_upgrade_pool_args,
    upgrade: *mut *mut rlibzfs_pool_upgrade,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        report(upgrade, || {
            let args = take!(args, rlibzfs_upgrade_pool_args => UpgradePoolArgs { pool, dry_run });
            Ok(library(zfs)?.upgrade_pool(&args)?)
        })
    }
}

#[cfg(test)]
mod tests;
