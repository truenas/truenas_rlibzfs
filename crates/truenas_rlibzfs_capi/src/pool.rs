// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Reading imported pools.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;
use std::ptr;

use truenas_rlibzfs::{
    CheckpointState, CheckpointStats, Error, FeatureState, Pool, PoolArgs, PoolConfig, PoolMask, PoolStatus, PoolsArgs,
    RaidzExpandStats, RemovalStats, ScanFunc, ScanState, ScanStats, StatusExplanation, Vdev, VdevClass, VdevNameArgs,
};

use crate::block::Arena;
use crate::call::{Fail, answer, close, opened, pointer, result};
use crate::give::{
    Give, GiveStruct, Names, Numbered, array, convert, give, name, names_of, rlibzfs_names, rlibzfs_nvlist, states,
};
use crate::handle::{library, rlibzfs};
use crate::listing::{Listing, listing};
use crate::props::{prop_set, rlibzfs_props};
use crate::take::{self, Take, arg, choice, unknown_flag};
use crate::vdev::{Naming, rlibzfs_health, rlibzfs_pool_state, rlibzfs_vdev, rlibzfs_vdev_name_args};

/// For `want` and `mask`: the configuration with the statistics of each vdev, the state of each feature and the health.
pub const RLIBZFS_POOL_CONFIG: u32 = 1;
/// For `want` and `mask`: the user properties, whose names hold a colon.
pub const RLIBZFS_POOL_USER_PROPS: u32 = 2;
/// For `want` and `mask`: the status that `zpool status` explains. It brings the configuration, and reads the pool's
/// properties, the host id and the files that the `compatibility` property names.
pub const RLIBZFS_POOL_STATUS: u32 = 4;
/// For `want` and `mask`: the queues and histograms of each vdev's I/O. It brings the configuration.
pub const RLIBZFS_POOL_IO_STATS: u32 = 8;

const _: () = {
    assert!(PoolMask::CONFIG.bits() == RLIBZFS_POOL_CONFIG);
    assert!(PoolMask::USER_PROPS.bits() == RLIBZFS_POOL_USER_PROPS);
    assert!(PoolMask::STATUS.bits() == RLIBZFS_POOL_STATUS);
    assert!(PoolMask::IO_STATS.bits() == RLIBZFS_POOL_IO_STATS);
    assert!(PoolMask::all().bits() == 15);
};

impl Take<PoolMask> for u32 {
    unsafe fn take(self) -> Result<PoolMask, Fail> {
        PoolMask::from_bits(self).ok_or_else(|| unknown_flag(self))
    }
}

/// Why `zpool status` calls a pool out, with the numbers of libzfs's `zpool_status_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_pool_status {
    /// The cache file is corrupt.
    RLIBZFS_POOL_STATUS_CORRUPT_CACHE = 0,
    /// A device is missing, and the pool has the redundancy to go on.
    RLIBZFS_POOL_STATUS_MISSING_DEV_R = 1,
    /// A device is missing, and the pool does not have the redundancy to go on.
    RLIBZFS_POOL_STATUS_MISSING_DEV_NR = 2,
    /// A device's label is corrupt, and the pool has the redundancy to go on.
    RLIBZFS_POOL_STATUS_CORRUPT_LABEL_R = 3,
    /// A device's label is corrupt, and the pool does not have the redundancy to go on.
    RLIBZFS_POOL_STATUS_CORRUPT_LABEL_NR = 4,
    /// The sum of the vdevs' GUIDs does not match the label.
    RLIBZFS_POOL_STATUS_BAD_GUID_SUM = 5,
    /// The pool's metadata is corrupt.
    RLIBZFS_POOL_STATUS_CORRUPT_POOL = 6,
    /// The error log has entries.
    RLIBZFS_POOL_STATUS_CORRUPT_DATA = 7,
    /// A device is degraded or has errors.
    RLIBZFS_POOL_STATUS_FAILING_DEV = 8,
    /// The pool's version is newer than the module's.
    RLIBZFS_POOL_STATUS_VERSION_NEWER = 9,
    /// Another host used the pool last.
    RLIBZFS_POOL_STATUS_HOSTID_MISMATCH = 10,
    /// Multihost protection found the pool active on another host.
    RLIBZFS_POOL_STATUS_HOSTID_ACTIVE = 11,
    /// Multihost protection needs a host id, and the system has none.
    RLIBZFS_POOL_STATUS_HOSTID_REQUIRED = 12,
    /// I/O is suspended, and waits for the devices to come back.
    RLIBZFS_POOL_STATUS_IO_FAILURE_WAIT = 13,
    /// I/O is suspended, and new writes fail.
    RLIBZFS_POOL_STATUS_IO_FAILURE_CONTINUE = 14,
    /// Multihost protection suspended I/O.
    RLIBZFS_POOL_STATUS_IO_FAILURE_MMP = 15,
    /// The intent log could not be read.
    RLIBZFS_POOL_STATUS_BAD_LOG = 16,
    /// The pool has an erratum, which `errata` of its configuration tells.
    RLIBZFS_POOL_STATUS_ERRATA = 17,
    /// The pool uses features that the module cannot read.
    RLIBZFS_POOL_STATUS_UNSUP_FEAT_READ = 18,
    /// The pool uses features that the module cannot write, so it can only be imported read-only.
    RLIBZFS_POOL_STATUS_UNSUP_FEAT_WRITE = 19,
    /// A device is faulted, and the pool has the redundancy to go on.
    RLIBZFS_POOL_STATUS_FAULTED_DEV_R = 20,
    /// A device is faulted, and the pool does not have the redundancy to go on.
    RLIBZFS_POOL_STATUS_FAULTED_DEV_NR = 21,
    /// The pool's version is older than feature flags.
    RLIBZFS_POOL_STATUS_VERSION_OLDER = 22,
    /// The pool has not enabled every feature that its `compatibility` property allows.
    RLIBZFS_POOL_STATUS_FEAT_DISABLED = 23,
    /// A resilver is running.
    RLIBZFS_POOL_STATUS_RESILVERING = 24,
    /// A device is offline.
    RLIBZFS_POOL_STATUS_OFFLINE_DEV = 25,
    /// A device was removed.
    RLIBZFS_POOL_STATUS_REMOVED_DEV = 26,
    /// A sequential rebuild is running.
    RLIBZFS_POOL_STATUS_REBUILDING = 27,
    /// A sequential rebuild finished after the last scrub, so the pool needs one.
    RLIBZFS_POOL_STATUS_REBUILD_SCRUB = 28,
    /// A vdev's ashift is smaller than the sectors of its device.
    RLIBZFS_POOL_STATUS_NON_NATIVE_ASHIFT = 29,
    /// The files that the `compatibility` property names could not be read.
    RLIBZFS_POOL_STATUS_COMPATIBILITY_ERR = 30,
    /// The pool enabled features that its `compatibility` property does not allow.
    RLIBZFS_POOL_STATUS_INCOMPATIBLE_FEAT = 31,
    /// Nothing is wrong.
    RLIBZFS_POOL_STATUS_OK = 32,
}

choice!(PoolStatus => rlibzfs_pool_status {
    CorruptCache: RLIBZFS_POOL_STATUS_CORRUPT_CACHE,
    MissingDevR: RLIBZFS_POOL_STATUS_MISSING_DEV_R,
    MissingDevNr: RLIBZFS_POOL_STATUS_MISSING_DEV_NR,
    CorruptLabelR: RLIBZFS_POOL_STATUS_CORRUPT_LABEL_R,
    CorruptLabelNr: RLIBZFS_POOL_STATUS_CORRUPT_LABEL_NR,
    BadGuidSum: RLIBZFS_POOL_STATUS_BAD_GUID_SUM,
    CorruptPool: RLIBZFS_POOL_STATUS_CORRUPT_POOL,
    CorruptData: RLIBZFS_POOL_STATUS_CORRUPT_DATA,
    FailingDev: RLIBZFS_POOL_STATUS_FAILING_DEV,
    VersionNewer: RLIBZFS_POOL_STATUS_VERSION_NEWER,
    HostidMismatch: RLIBZFS_POOL_STATUS_HOSTID_MISMATCH,
    HostidActive: RLIBZFS_POOL_STATUS_HOSTID_ACTIVE,
    HostidRequired: RLIBZFS_POOL_STATUS_HOSTID_REQUIRED,
    IoFailureWait: RLIBZFS_POOL_STATUS_IO_FAILURE_WAIT,
    IoFailureContinue: RLIBZFS_POOL_STATUS_IO_FAILURE_CONTINUE,
    IoFailureMmp: RLIBZFS_POOL_STATUS_IO_FAILURE_MMP,
    BadLog: RLIBZFS_POOL_STATUS_BAD_LOG,
    Errata: RLIBZFS_POOL_STATUS_ERRATA,
    UnsupFeatRead: RLIBZFS_POOL_STATUS_UNSUP_FEAT_READ,
    UnsupFeatWrite: RLIBZFS_POOL_STATUS_UNSUP_FEAT_WRITE,
    FaultedDevR: RLIBZFS_POOL_STATUS_FAULTED_DEV_R,
    FaultedDevNr: RLIBZFS_POOL_STATUS_FAULTED_DEV_NR,
    VersionOlder: RLIBZFS_POOL_STATUS_VERSION_OLDER,
    FeatDisabled: RLIBZFS_POOL_STATUS_FEAT_DISABLED,
    Resilvering: RLIBZFS_POOL_STATUS_RESILVERING,
    OfflineDev: RLIBZFS_POOL_STATUS_OFFLINE_DEV,
    RemovedDev: RLIBZFS_POOL_STATUS_REMOVED_DEV,
    Rebuilding: RLIBZFS_POOL_STATUS_REBUILDING,
    RebuildScrub: RLIBZFS_POOL_STATUS_REBUILD_SCRUB,
    NonNativeAshift: RLIBZFS_POOL_STATUS_NON_NATIVE_ASHIFT,
    CompatibilityErr: RLIBZFS_POOL_STATUS_COMPATIBILITY_ERR,
    IncompatibleFeat: RLIBZFS_POOL_STATUS_INCOMPATIBLE_FEAT,
    Ok: RLIBZFS_POOL_STATUS_OK,
});

static POOL_STATUS_NAMES: Names = Names::new(|| names_of(|status: PoolStatus| Some(status.name())));

/// The name of a status in libzfs, such as `ZPOOL_STATUS_FEAT_DISABLED`, or NULL for one that is not listed. It is not
/// freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_pool_status_name(status: MaybeUninit<rlibzfs_pool_status>) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    unsafe { name(&POOL_STATUS_NAMES, status) }
}

/// A pool's status with what `zpool status` says about it, or `zpool import` about a pool that is not imported.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_pool_status_info {
    /// The status.
    pub status: rlibzfs_pool_status,
    /// The message id, such as `ZFS-8000-8A`, or NULL.
    pub msgid: *const c_char,
    /// Whether it reports errors that an administrator can repair without a restore from backup.
    pub is_recoverable_error: bool,
    /// Whether it reports errors that take a restore from backup.
    pub is_unrecoverable_error: bool,
    /// Whether the pool's I/O is suspended.
    pub is_suspended: bool,
    /// Why the pool is called out, or NULL when nothing is said of the status.
    pub reason: *const c_char,
    /// What to do about it, or NULL.
    pub action: *const c_char,
    /// The page of the OpenZFS documentation on it, or NULL.
    pub url: *const c_char,
}

impl Give for (PoolStatus, Option<StatusExplanation>) {
    type C = rlibzfs_pool_status_info;

    fn give(&self, arena: &mut Arena) -> rlibzfs_pool_status_info {
        let (status, explanation) = self;
        let (reason, action, url) = match explanation {
            Some(StatusExplanation { reason, action, url }) => {
                (reason.give(arena), action.give(arena), url.give(arena))
            }
            None => (ptr::null(), ptr::null(), ptr::null()),
        };
        rlibzfs_pool_status_info {
            status: status.give(arena),
            msgid: status.msgid().give(arena),
            is_recoverable_error: status.is_recoverable_error(),
            is_unrecoverable_error: status.is_unrecoverable_error(),
            is_suspended: status.is_suspended(),
            reason,
            action,
            url,
        }
    }
}

impl GiveStruct for (PoolStatus, Option<StatusExplanation>) {}

/// What a scan does.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_scan_func {
    /// Nothing.
    RLIBZFS_SCAN_FUNC_NONE = 0,
    /// A scrub.
    RLIBZFS_SCAN_FUNC_SCRUB = 1,
    /// A resilver.
    RLIBZFS_SCAN_FUNC_RESILVER = 2,
    /// A scrub of the blocks in the error log.
    RLIBZFS_SCAN_FUNC_ERRORSCRUB = 3,
}

states!(ScanFunc => rlibzfs_scan_func {
    None: RLIBZFS_SCAN_FUNC_NONE,
    Scrub: RLIBZFS_SCAN_FUNC_SCRUB,
    Resilver: RLIBZFS_SCAN_FUNC_RESILVER,
    ErrorScrub: RLIBZFS_SCAN_FUNC_ERRORSCRUB,
});

static SCAN_FUNC_NAMES: Names = Names::new(|| names_of(ScanFunc::name));

/// The name of what a scan does, such as `SCRUB`, or NULL for a number that is not listed. It is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_scan_func_name(func: MaybeUninit<rlibzfs_scan_func>) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    unsafe { name(&SCAN_FUNC_NAMES, func) }
}

/// How far a scan, a removal or an expansion got.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_scan_state {
    /// It never ran.
    RLIBZFS_SCAN_STATE_NONE = 0,
    /// It is running.
    RLIBZFS_SCAN_STATE_SCANNING = 1,
    /// It finished.
    RLIBZFS_SCAN_STATE_FINISHED = 2,
    /// It was canceled.
    RLIBZFS_SCAN_STATE_CANCELED = 3,
    /// It is scrubbing the blocks in the error log.
    RLIBZFS_SCAN_STATE_ERRORSCRUBBING = 4,
}

states!(ScanState => rlibzfs_scan_state {
    None: RLIBZFS_SCAN_STATE_NONE,
    Scanning: RLIBZFS_SCAN_STATE_SCANNING,
    Finished: RLIBZFS_SCAN_STATE_FINISHED,
    Canceled: RLIBZFS_SCAN_STATE_CANCELED,
    ErrorScrubbing: RLIBZFS_SCAN_STATE_ERRORSCRUBBING,
});

static SCAN_STATE_NAMES: Names = Names::new(|| names_of(ScanState::name));

/// The name of how far a scan got, such as `FINISHED`, or NULL for a number that is not listed. It is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_scan_state_name(state: MaybeUninit<rlibzfs_scan_state>) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    unsafe { name(&SCAN_STATE_NAMES, state) }
}

/// The last or current scrub or resilver of a pool. Times are in seconds since the epoch.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_scan_stats {
    /// What it does.
    pub func: MaybeUninit<rlibzfs_scan_func>,
    /// How far it got.
    pub state: MaybeUninit<rlibzfs_scan_state>,
    /// How much of a running one is done, in percent as `zpool status` shows it, or -1 when none is running.
    pub percent_done: f64,
    /// When it started.
    pub start_time: u64,
    /// When it ended.
    pub end_time: u64,
    /// Bytes that it has to scan.
    pub to_examine: u64,
    /// Bytes that it found.
    pub examined: u64,
    /// Bytes that it skipped.
    pub skipped: u64,
    /// Bytes that it repaired or resilvered.
    pub processed: u64,
    /// Errors that it met.
    pub errors: u64,
    /// Bytes that it found in the current pass.
    pub pass_exam: u64,
    /// When the current pass started.
    pub pass_start: u64,
    /// When a paused scrub was paused, or 0.
    pub pass_scrub_pause: u64,
    /// Seconds that the scrub was paused in the current pass.
    pub pass_scrub_spent_paused: u64,
    /// Bytes issued in the current pass.
    pub pass_issued: u64,
    /// Bytes issued.
    pub issued: u64,
    /// What the last error scrub did.
    pub error_scrub_func: MaybeUninit<rlibzfs_scan_func>,
    /// How far the error scrub got.
    pub error_scrub_state: MaybeUninit<rlibzfs_scan_state>,
    /// When the error scrub started.
    pub error_scrub_start: u64,
    /// When the error scrub ended.
    pub error_scrub_end: u64,
    /// Error blocks that the error scrub issued I/O for.
    pub error_scrub_examined: u64,
    /// Error blocks that are left to it.
    pub error_scrub_to_be_examined: u64,
    /// When a paused error scrub was paused, or 0.
    pub pass_error_scrub_pause: u64,
}

give!(ScanStats => rlibzfs_scan_stats {
    func, state, start_time, end_time, to_examine, examined, skipped, processed, errors, pass_exam, pass_start,
    pass_scrub_pause, pass_scrub_spent_paused, pass_issued, issued, error_scrub_func, error_scrub_state,
    error_scrub_start, error_scrub_end, error_scrub_examined, error_scrub_to_be_examined, pass_error_scrub_pause,
} with { percent_done: ScanStats::percent_done });

/// The last or current removal of a top-level vdev. Times are in seconds since the epoch.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_removal_stats {
    /// How far it got.
    pub state: MaybeUninit<rlibzfs_scan_state>,
    /// The id of the vdev.
    pub removing_vdev: u64,
    /// When it started.
    pub start_time: u64,
    /// When it ended.
    pub end_time: u64,
    /// Bytes that it has to copy.
    pub to_copy: u64,
    /// Bytes that it copied.
    pub copied: u64,
    /// Bytes of memory that the mappings of every removed vdev take.
    pub mapping_memory: u64,
}

give!(RemovalStats => rlibzfs_removal_stats {
    state, removing_vdev, start_time, end_time, to_copy, copied, mapping_memory,
});

/// The state of a pool's checkpoint.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_checkpoint_state {
    /// There is none.
    RLIBZFS_CHECKPOINT_STATE_NONE = 0,
    /// It exists.
    RLIBZFS_CHECKPOINT_STATE_EXISTS = 1,
    /// It is being discarded.
    RLIBZFS_CHECKPOINT_STATE_DISCARDING = 2,
}

states!(CheckpointState => rlibzfs_checkpoint_state {
    None: RLIBZFS_CHECKPOINT_STATE_NONE,
    Exists: RLIBZFS_CHECKPOINT_STATE_EXISTS,
    Discarding: RLIBZFS_CHECKPOINT_STATE_DISCARDING,
});

/// A pool's checkpoint.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_checkpoint_stats {
    /// Its state.
    pub state: MaybeUninit<rlibzfs_checkpoint_state>,
    /// When it was taken or its discard started, in seconds since the epoch.
    pub start_time: u64,
    /// Bytes that it holds.
    pub space: u64,
}

give!(CheckpointStats => rlibzfs_checkpoint_stats { state, start_time, space });

/// The last or current expansion of a RAID-Z vdev. Times are in seconds since the epoch.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_raidz_expand_stats {
    /// How far it got.
    pub state: MaybeUninit<rlibzfs_scan_state>,
    /// The id of the vdev.
    pub expanding_vdev: u64,
    /// When it started.
    pub start_time: u64,
    /// When it ended.
    pub end_time: u64,
    /// Bytes that it has to move.
    pub to_reflow: u64,
    /// Bytes that it moved.
    pub reflowed: u64,
    /// Whether it waits for a resilver.
    pub waiting_for_resilver: bool,
}

give!(RaidzExpandStats => rlibzfs_raidz_expand_stats {
    state, expanding_vdev, start_time, end_time, to_reflow, reflowed, waiting_for_resilver,
});

/// How many times a pool uses a feature that it enabled.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_feature_stat {
    /// The feature's GUID.
    pub guid: *const c_char,
    /// How many times it is used. A feature is active unless this is 0.
    pub refcount: u64,
}

/// The configuration of a pool, with the statistics of its vdevs.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_pool_config {
    /// The pool's name.
    pub name: *const c_char,
    /// The pool's GUID.
    pub guid: u64,
    /// The pool's state.
    pub state: MaybeUninit<rlibzfs_pool_state>,
    /// The version on disk, 5000 once the pool has feature flags.
    pub version: u64,
    /// The transaction group that the configuration was written in.
    pub txg: u64,
    /// The id of the host that imported the pool.
    pub hostid: u64,
    /// The name of that host, or NULL.
    pub hostname: *const c_char,
    /// The `comment` property, or NULL.
    pub comment: *const c_char,
    /// The `compatibility` property, or NULL.
    pub compatibility: *const c_char,
    /// The `bootfs` property of a pool that is not imported, or NULL.
    pub bootfs: *const c_char,
    /// When a pool that is not imported was last written to, in seconds since the epoch.
    pub timestamp: u64,
    /// The number of the erratum that the pool has, or 0.
    pub errata: u64,
    /// How many entries the pool's error log has.
    pub error_count: u64,
    /// The failure mode that the pool was suspended with, if it is suspended.
    pub suspended: u64,
    /// Why the pool was suspended: 1 for I/O errors, 2 for multihost protection.
    pub suspended_reason: u64,
    /// The root of the tree of vdevs.
    pub vdev_tree: rlibzfs_vdev,
    /// The hot spares.
    pub spares: *const rlibzfs_vdev,
    /// How many there are.
    pub num_spares: usize,
    /// The cache devices.
    pub l2cache: *const rlibzfs_vdev,
    /// How many there are.
    pub num_l2cache: usize,
    /// The last or current scrub or resilver, or NULL.
    pub scan: *const rlibzfs_scan_stats,
    /// The last or current removal of a top-level vdev, or NULL.
    pub removal: *const rlibzfs_removal_stats,
    /// The checkpoint, or NULL.
    pub checkpoint: *const rlibzfs_checkpoint_stats,
    /// The last or current expansion of a RAID-Z vdev, or NULL.
    pub raidz_expand: *const rlibzfs_raidz_expand_stats,
    /// The GUIDs of the features that a module needs to read the pool.
    pub features_for_read: *const *const c_char,
    /// How many there are.
    pub num_features_for_read: usize,
    /// How many times each enabled feature is used.
    pub feature_stats: *const rlibzfs_feature_stat,
    /// How many there are.
    pub num_feature_stats: usize,
    /// What the kernel learned while it tried to load a pool that is not imported or that it could not open.
    pub load_info: rlibzfs_nvlist,
}

/// Something of a pool's, with how its vdevs are to be named.
#[derive(Debug)]
pub(crate) struct Named<T>(pub(crate) T, pub(crate) VdevNameArgs);

fn class_of(config: &PoolConfig, vdev: &Vdev) -> Option<VdevClass> {
    let mut classes = VdevClass::VALUES.iter().map(|&(class, _)| class);
    classes.find(|&class| config.vdevs(class).any(|other| ptr::eq(other, vdev)))
}

impl Give for Named<&PoolConfig> {
    type C = rlibzfs_pool_config;

    fn give(&self, arena: &mut Arena) -> rlibzfs_pool_config {
        let Self(config, args) = *self;
        let naming = Naming {
            args: &args,
            class: &|vdev| class_of(config, vdev),
        };
        let vdev_tree = naming.give(&config.vdev_tree, arena);
        let (spares, num_spares) = naming.array(&config.spares, arena);
        let (l2cache, num_l2cache) = naming.array(&config.l2cache, arena);
        let (features_for_read, num_features_for_read) = array(&config.features_for_read, arena);
        let feature_stats = config
            .feature_stats
            .iter()
            .map(|(guid, refcount)| rlibzfs_feature_stat {
                guid: guid.give(arena),
                refcount: *refcount,
            });
        let feature_stats: Vec<_> = feature_stats.collect();
        let num_feature_stats = feature_stats.len();
        let feature_stats = arena.array(feature_stats);
        convert!(config, arena, PoolConfig {
            name, guid, state, version, txg, hostid, hostname, comment, compatibility, bootfs, timestamp, errata,
            error_count, suspended, suspended_reason, scan, removal, checkpoint, raidz_expand, load_info;
            vdev_tree, spares, l2cache, features_for_read, feature_stats
        } => rlibzfs_pool_config {
            vdev_tree, spares, num_spares, l2cache, num_l2cache, features_for_read, num_features_for_read,
            feature_stats, num_feature_stats
        })
    }
}

impl GiveStruct for Named<&PoolConfig> {}

/// The state of a pool feature.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_feature_state {
    /// The pool has not enabled it.
    RLIBZFS_FEATURE_STATE_DISABLED = 0,
    /// The pool enabled it, and nothing uses it yet.
    RLIBZFS_FEATURE_STATE_ENABLED = 1,
    /// Something uses it, so the pool needs it.
    RLIBZFS_FEATURE_STATE_ACTIVE = 2,
}

choice!(FeatureState => rlibzfs_feature_state {
    Disabled: RLIBZFS_FEATURE_STATE_DISABLED,
    Enabled: RLIBZFS_FEATURE_STATE_ENABLED,
    Active: RLIBZFS_FEATURE_STATE_ACTIVE,
});

/// A feature of a pool.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_pool_feature_state {
    /// The feature's name, or the GUID of one that the pool enabled and the library does not know.
    pub name: *const c_char,
    /// Its state.
    pub state: rlibzfs_feature_state,
}

impl Give for (&String, &FeatureState) {
    type C = rlibzfs_pool_feature_state;

    fn give(&self, arena: &mut Arena) -> rlibzfs_pool_feature_state {
        let (name, state) = self;
        rlibzfs_pool_feature_state {
            name: name.give(arena),
            state: state.give(arena),
        }
    }
}

/// An imported pool.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_pool {
    /// The name.
    pub name: *const c_char,
    /// The parts of `want` that came, as `RLIBZFS_POOL_*` added up.
    pub mask: u32,
    /// The configuration, or NULL unless `RLIBZFS_POOL_CONFIG` is in `mask`.
    pub config: *const rlibzfs_pool_config,
    /// Why the kernel could not open the pool, such as `EIO` for a faulted one, when it still had the configuration to
    /// return, or 0.
    pub errnum: c_int,
    /// The health, which comes with the configuration.
    pub health: rlibzfs_health,
    /// The properties that were asked for, or NULL when none was or the kernel could not open the pool to read them.
    pub props: *const rlibzfs_props,
    /// The status, or NULL unless `RLIBZFS_POOL_STATUS` is in `mask`.
    pub status: *const rlibzfs_pool_status_info,
    /// The state of every feature that the library knows or the pool enabled, which comes with the configuration.
    pub features: *const rlibzfs_pool_feature_state,
    /// How many there are.
    pub num_features: usize,
}

impl Give for Named<Pool> {
    type C = rlibzfs_pool;

    fn give(&self, arena: &mut Arena) -> rlibzfs_pool {
        let Self(pool, names) = self;
        let status = pool.status().map(|status| (*status, pool.status_explanation()));
        let features = pool.features().unwrap_or_default();
        let (features, num_features) = array(&features, arena);
        rlibzfs_pool {
            name: pool.name().give(arena),
            mask: pool.mask().bits(),
            config: pool.config().map(|config| Named(config, *names)).give(arena),
            errnum: pool.error().map_or(0, |errno| errno.0),
            health: pool.health().give(arena),
            props: pool.props().give(arena),
            status: status.give(arena),
            features,
            num_features,
        }
    }
}

/// What `rlibzfs_pool()` reads.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_pool_args {
    /// The pool's name. It has to be given.
    pub name: *const c_char,
    /// The names of the properties to read. Any of them costs the one ioctl that reads them all.
    pub props: *const *const c_char,
    /// How many there are.
    pub num_props: usize,
    /// Reads every property, whatever `props` names.
    pub all_props: MaybeUninit<bool>,
    /// What else to read, as `RLIBZFS_POOL_*` added up.
    pub want: u32,
    /// How to name the vdevs.
    pub vdev_names: rlibzfs_vdev_name_args,
}

/// Reads one imported pool. With nothing asked for it only looks the name up. It can block while the pool's I/O is
/// suspended.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_pool(zfs: *const rlibzfs, args: *const rlibzfs_pool_args) -> *mut rlibzfs_pool {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe {
        let rlibzfs_pool_args {
            name,
            props,
            num_props,
            all_props,
            want,
            vdev_names,
        } = take::args(args);
        let args = PoolArgs {
            name: arg!(name),
            props: prop_set(props, num_props, all_props)?,
            want: arg!(want),
        };
        let names = arg!(vdev_names);
        Ok(Named(library(zfs)?.pool(&args)?, names))
    })
}

/// Whether an imported pool has the name, which one that is faulted or suspended has too.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_pool_exists(zfs: *const rlibzfs, name: *const c_char, exists: *mut bool) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe { answer(exists, || Ok(library(zfs)?.pool_exists(arg!(name))?)) }
}

/// The names of the imported pools.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_pool_names(zfs: *const rlibzfs) -> *mut rlibzfs_names {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe { Ok(library(zfs)?.pool_names()?) })
}

type Items = Box<dyn Iterator<Item = Result<Named<Pool>, Error>>>;

/// A listing of imported pools.
#[derive(Debug)]
pub struct rlibzfs_pools {
    list: Listing<Items, Named<Pool>>,
}

/// What `rlibzfs_pools()` reads of each pool.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_pools_args {
    /// The names of the properties to read, as for `rlibzfs_pool()`.
    pub props: *const *const c_char,
    /// How many there are.
    pub num_props: usize,
    /// Reads every property, whatever `props` names.
    pub all_props: MaybeUninit<bool>,
    /// What else to read, as `RLIBZFS_POOL_*` added up.
    pub want: u32,
    /// How to name the vdevs.
    pub vdev_names: rlibzfs_vdev_name_args,
}

/// Lists the imported pools. After an item that failed it goes on with the next pool.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_pools(zfs: *const rlibzfs, args: *const rlibzfs_pools_args) -> *mut rlibzfs_pools {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let rlibzfs_pools_args {
            props,
            num_props,
            all_props,
            want,
            vdev_names,
        } = take::args(args);
        let args = PoolsArgs {
            props: prop_set(props, num_props, all_props)?,
            want: arg!(want),
        };
        let names: VdevNameArgs = arg!(vdev_names);
        let list = Listing::open(zfs, |zfs| {
            let pools = zfs.pools(&args)?;
            Ok(Box::new(pools.map(move |pool| Ok(Named(pool?, names)))) as Items)
        })?;
        Ok(rlibzfs_pools { list })
    })
}

/// The next pool, which lasts until the next read or the close.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_pools_read(list: *mut rlibzfs_pools) -> *const rlibzfs_pool {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { listing(list)?.list.read() })
}

/// Ends a listing. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_pools_close(list: *mut rlibzfs_pools) {
    // SAFETY: the caller keeps the header's rules.
    unsafe { close(list) };
}

pub mod create;
pub mod import;
pub mod maintenance;
pub mod topology;

#[cfg(test)]
mod tests;
