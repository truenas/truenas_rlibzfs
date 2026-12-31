// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Vdevs, their statistics, properties and labels.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;
use std::os::fd::BorrowedFd;

use truenas_rlibzfs::{
    ActionState, Health, IoClassStats, PoolState, RebuildState, RebuildStats, Vdev, VdevAux, VdevClass, VdevIoStats,
    VdevLabel, VdevNameArgs, VdevPropertiesArgs, VdevState, VdevStats, clear_vdev_label, read_vdev_label,
};

use crate::block::{Arena, Owned};
use crate::call::{Fail, answer, pointer, result};
use crate::give::{Give, GiveStruct, Names, array, convert, give, name, names_of, states};
use crate::handle::{library, rlibzfs};
use crate::props::rlibzfs_props;
use crate::take::{Take, arg, choice, take};

/// The health of a pool or vdev, as `zpool list` and `zpool status` show it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_health {
    /// Not read.
    RLIBZFS_HEALTH_NONE = 0,
    /// Every vdev works.
    RLIBZFS_HEALTH_ONLINE = 1,
    /// It works with reduced redundancy.
    RLIBZFS_HEALTH_DEGRADED = 2,
    /// It cannot be used.
    RLIBZFS_HEALTH_FAULTED = 3,
    /// It is offline.
    RLIBZFS_HEALTH_OFFLINE = 4,
    /// It cannot be opened.
    RLIBZFS_HEALTH_UNAVAIL = 5,
    /// The device was removed.
    RLIBZFS_HEALTH_REMOVED = 6,
    /// It was split off into another pool.
    RLIBZFS_HEALTH_SPLIT = 7,
    /// I/O to the pool is suspended.
    RLIBZFS_HEALTH_SUSPENDED = 8,
    /// It is in a state without a name.
    RLIBZFS_HEALTH_UNKNOWN = 9,
}

choice!(Health => rlibzfs_health {
    Online: RLIBZFS_HEALTH_ONLINE,
    Degraded: RLIBZFS_HEALTH_DEGRADED,
    Faulted: RLIBZFS_HEALTH_FAULTED,
    Offline: RLIBZFS_HEALTH_OFFLINE,
    Unavail: RLIBZFS_HEALTH_UNAVAIL,
    Removed: RLIBZFS_HEALTH_REMOVED,
    Split: RLIBZFS_HEALTH_SPLIT,
    Suspended: RLIBZFS_HEALTH_SUSPENDED,
    Unknown: RLIBZFS_HEALTH_UNKNOWN,
});

impl Give for Option<Health> {
    type C = rlibzfs_health;

    fn give(&self, arena: &mut Arena) -> rlibzfs_health {
        self.as_ref()
            .map_or(rlibzfs_health::RLIBZFS_HEALTH_NONE, |health| health.give(arena))
    }
}

static HEALTH_NAMES: Names = Names::new(|| names_of(|health: Health| Some(health.to_string())));

/// The name of a health, such as `ONLINE`, or NULL for `RLIBZFS_HEALTH_NONE`. It is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_health_name(health: MaybeUninit<rlibzfs_health>) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    unsafe { name(&HEALTH_NAMES, health) }
}

/// The state of a pool in its configuration or in the label of a device.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_pool_state {
    /// Imported.
    RLIBZFS_POOL_STATE_ACTIVE = 0,
    /// Exported.
    RLIBZFS_POOL_STATE_EXPORTED = 1,
    /// Destroyed.
    RLIBZFS_POOL_STATE_DESTROYED = 2,
    /// The label of a hot spare.
    RLIBZFS_POOL_STATE_SPARE = 3,
    /// The label of a cache device.
    RLIBZFS_POOL_STATE_L2CACHE = 4,
    /// Being created.
    RLIBZFS_POOL_STATE_UNINITIALIZED = 5,
    /// Could not be opened.
    RLIBZFS_POOL_STATE_UNAVAIL = 6,
    /// Another host may have it imported.
    RLIBZFS_POOL_STATE_POTENTIALLY_ACTIVE = 7,
}

states!(PoolState => rlibzfs_pool_state {
    Active: RLIBZFS_POOL_STATE_ACTIVE,
    Exported: RLIBZFS_POOL_STATE_EXPORTED,
    Destroyed: RLIBZFS_POOL_STATE_DESTROYED,
    Spare: RLIBZFS_POOL_STATE_SPARE,
    L2cache: RLIBZFS_POOL_STATE_L2CACHE,
    Uninitialized: RLIBZFS_POOL_STATE_UNINITIALIZED,
    Unavail: RLIBZFS_POOL_STATE_UNAVAIL,
    PotentiallyActive: RLIBZFS_POOL_STATE_POTENTIALLY_ACTIVE,
});

/// The state of a vdev.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_vdev_state {
    /// Not opened yet.
    RLIBZFS_VDEV_STATE_UNKNOWN = 0,
    /// Closed.
    RLIBZFS_VDEV_STATE_CLOSED = 1,
    /// Taken offline by an administrator.
    RLIBZFS_VDEV_STATE_OFFLINE = 2,
    /// Removed from the system.
    RLIBZFS_VDEV_STATE_REMOVED = 3,
    /// Could not be opened, for the reason in `aux`.
    RLIBZFS_VDEV_STATE_CANT_OPEN = 4,
    /// Faulted by too many errors or by an administrator.
    RLIBZFS_VDEV_STATE_FAULTED = 5,
    /// Works, but its redundancy is reduced.
    RLIBZFS_VDEV_STATE_DEGRADED = 6,
    /// Works.
    RLIBZFS_VDEV_STATE_HEALTHY = 7,
}

states!(VdevState => rlibzfs_vdev_state {
    Unknown: RLIBZFS_VDEV_STATE_UNKNOWN,
    Closed: RLIBZFS_VDEV_STATE_CLOSED,
    Offline: RLIBZFS_VDEV_STATE_OFFLINE,
    Removed: RLIBZFS_VDEV_STATE_REMOVED,
    CantOpen: RLIBZFS_VDEV_STATE_CANT_OPEN,
    Faulted: RLIBZFS_VDEV_STATE_FAULTED,
    Degraded: RLIBZFS_VDEV_STATE_DEGRADED,
    Healthy: RLIBZFS_VDEV_STATE_HEALTHY,
});

static VDEV_STATE_NAMES: Names = Names::new(|| names_of(VdevState::name));

/// The name of a vdev's state, such as `CANT_OPEN`, or `ONLINE` for a healthy one as `zpool status` shows it. It is
/// NULL for a state that is not listed, and it is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_vdev_state_name(state: MaybeUninit<rlibzfs_vdev_state>) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    unsafe { name(&VDEV_STATE_NAMES, state) }
}

/// Why a vdev is in its state.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_vdev_aux {
    /// No reason.
    RLIBZFS_VDEV_AUX_NONE = 0,
    /// The device could not be opened.
    RLIBZFS_VDEV_AUX_OPEN_FAILED = 1,
    /// The data on it is corrupt.
    RLIBZFS_VDEV_AUX_CORRUPT_DATA = 2,
    /// Too few of its children work.
    RLIBZFS_VDEV_AUX_NO_REPLICAS = 3,
    /// The sum of the vdevs' GUIDs does not match the label.
    RLIBZFS_VDEV_AUX_BAD_GUID_SUM = 4,
    /// The device is too small.
    RLIBZFS_VDEV_AUX_TOO_SMALL = 5,
    /// The label is bad.
    RLIBZFS_VDEV_AUX_BAD_LABEL = 6,
    /// Its version on disk is newer than the module's.
    RLIBZFS_VDEV_AUX_VERSION_NEWER = 7,
    /// Its version on disk is older than the module supports.
    RLIBZFS_VDEV_AUX_VERSION_OLDER = 8,
    /// The pool uses features that the module does not support.
    RLIBZFS_VDEV_AUX_UNSUP_FEAT = 9,
    /// A hot spare took its place.
    RLIBZFS_VDEV_AUX_SPARED = 10,
    /// It had too many errors.
    RLIBZFS_VDEV_AUX_ERR_EXCEEDED = 11,
    /// I/O failed.
    RLIBZFS_VDEV_AUX_IO_FAILURE = 12,
    /// The intent log could not be read.
    RLIBZFS_VDEV_AUX_BAD_LOG = 13,
    /// Faulted from outside ZFS.
    RLIBZFS_VDEV_AUX_EXTERNAL = 14,
    /// Split off into another pool.
    RLIBZFS_VDEV_AUX_SPLIT_POOL = 15,
    /// Its ashift is not valid.
    RLIBZFS_VDEV_AUX_BAD_ASHIFT = 16,
    /// Faulted from outside ZFS, across imports.
    RLIBZFS_VDEV_AUX_EXTERNAL_PERSIST = 17,
    /// The pool is active on another host.
    RLIBZFS_VDEV_AUX_ACTIVE = 18,
    /// All of its children are offline.
    RLIBZFS_VDEV_AUX_CHILDREN_OFFLINE = 19,
    /// Its ashift is larger than the pool allows.
    RLIBZFS_VDEV_AUX_ASHIFT_TOO_BIG = 20,
}

states!(VdevAux => rlibzfs_vdev_aux {
    None: RLIBZFS_VDEV_AUX_NONE,
    OpenFailed: RLIBZFS_VDEV_AUX_OPEN_FAILED,
    CorruptData: RLIBZFS_VDEV_AUX_CORRUPT_DATA,
    NoReplicas: RLIBZFS_VDEV_AUX_NO_REPLICAS,
    BadGuidSum: RLIBZFS_VDEV_AUX_BAD_GUID_SUM,
    TooSmall: RLIBZFS_VDEV_AUX_TOO_SMALL,
    BadLabel: RLIBZFS_VDEV_AUX_BAD_LABEL,
    VersionNewer: RLIBZFS_VDEV_AUX_VERSION_NEWER,
    VersionOlder: RLIBZFS_VDEV_AUX_VERSION_OLDER,
    UnsupFeat: RLIBZFS_VDEV_AUX_UNSUP_FEAT,
    Spared: RLIBZFS_VDEV_AUX_SPARED,
    ErrExceeded: RLIBZFS_VDEV_AUX_ERR_EXCEEDED,
    IoFailure: RLIBZFS_VDEV_AUX_IO_FAILURE,
    BadLog: RLIBZFS_VDEV_AUX_BAD_LOG,
    External: RLIBZFS_VDEV_AUX_EXTERNAL,
    SplitPool: RLIBZFS_VDEV_AUX_SPLIT_POOL,
    BadAshift: RLIBZFS_VDEV_AUX_BAD_ASHIFT,
    ExternalPersist: RLIBZFS_VDEV_AUX_EXTERNAL_PERSIST,
    Active: RLIBZFS_VDEV_AUX_ACTIVE,
    ChildrenOffline: RLIBZFS_VDEV_AUX_CHILDREN_OFFLINE,
    AshiftTooBig: RLIBZFS_VDEV_AUX_ASHIFT_TOO_BIG,
});

/// How far initializing or trimming a vdev got.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_action_state {
    /// It never ran.
    RLIBZFS_ACTION_STATE_NONE = 0,
    /// It is running.
    RLIBZFS_ACTION_STATE_ACTIVE = 1,
    /// It was canceled.
    RLIBZFS_ACTION_STATE_CANCELED = 2,
    /// It is suspended.
    RLIBZFS_ACTION_STATE_SUSPENDED = 3,
    /// It finished.
    RLIBZFS_ACTION_STATE_COMPLETE = 4,
}

states!(ActionState => rlibzfs_action_state {
    None: RLIBZFS_ACTION_STATE_NONE,
    Active: RLIBZFS_ACTION_STATE_ACTIVE,
    Canceled: RLIBZFS_ACTION_STATE_CANCELED,
    Suspended: RLIBZFS_ACTION_STATE_SUSPENDED,
    Complete: RLIBZFS_ACTION_STATE_COMPLETE,
});

/// How far a sequential rebuild got.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_rebuild_state {
    /// It never ran.
    RLIBZFS_REBUILD_STATE_NONE = 0,
    /// It is running.
    RLIBZFS_REBUILD_STATE_ACTIVE = 1,
    /// It was canceled.
    RLIBZFS_REBUILD_STATE_CANCELED = 2,
    /// It finished.
    RLIBZFS_REBUILD_STATE_COMPLETE = 3,
}

states!(RebuildState => rlibzfs_rebuild_state {
    None: RLIBZFS_REBUILD_STATE_NONE,
    Active: RLIBZFS_REBUILD_STATE_ACTIVE,
    Canceled: RLIBZFS_REBUILD_STATE_CANCELED,
    Complete: RLIBZFS_REBUILD_STATE_COMPLETE,
});

/// A class of a pool's top-level vdevs, hot spares and cache devices, as `zpool status` groups them.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_vdev_class {
    /// None, as for a vdev beneath another, and for what a removed log device or vdev left.
    RLIBZFS_VDEV_CLASS_NONE = 0,
    /// It holds the pool's data.
    RLIBZFS_VDEV_CLASS_STORAGE = 1,
    /// It holds the intent log.
    RLIBZFS_VDEV_CLASS_LOG = 2,
    /// It holds metadata and small blocks.
    RLIBZFS_VDEV_CLASS_SPECIAL = 3,
    /// It holds the dedup tables.
    RLIBZFS_VDEV_CLASS_DEDUP = 4,
    /// A cache device.
    RLIBZFS_VDEV_CLASS_CACHE = 5,
    /// A hot spare.
    RLIBZFS_VDEV_CLASS_SPARE = 6,
}

choice!(VdevClass => rlibzfs_vdev_class {
    Storage: RLIBZFS_VDEV_CLASS_STORAGE,
    Log: RLIBZFS_VDEV_CLASS_LOG,
    Special: RLIBZFS_VDEV_CLASS_SPECIAL,
    Dedup: RLIBZFS_VDEV_CLASS_DEDUP,
    Cache: RLIBZFS_VDEV_CLASS_CACHE,
    Spare: RLIBZFS_VDEV_CLASS_SPARE,
});

impl Give for Option<VdevClass> {
    type C = rlibzfs_vdev_class;

    fn give(&self, arena: &mut Arena) -> rlibzfs_vdev_class {
        self.as_ref()
            .map_or(rlibzfs_vdev_class::RLIBZFS_VDEV_CLASS_NONE, |class| class.give(arena))
    }
}

static VDEV_CLASS_NAMES: Names = Names::new(|| names_of(|class: VdevClass| Some(class.to_string())));

/// The name of a class, such as `special`, or NULL for `RLIBZFS_VDEV_CLASS_NONE`. It is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_vdev_class_name(vdev_class: MaybeUninit<rlibzfs_vdev_class>) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    unsafe { name(&VDEV_CLASS_NAMES, vdev_class) }
}

/// The statistics of a vdev. The bytes are those of the vdev's own space.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_vdev_stats {
    /// Nanoseconds since the vdev was loaded.
    pub timestamp: u64,
    /// The state.
    pub state: MaybeUninit<rlibzfs_vdev_state>,
    /// Why it is in its state.
    pub aux: MaybeUninit<rlibzfs_vdev_aux>,
    /// The state and its reason as `zpool status` shows them in one word.
    pub health: rlibzfs_health,
    /// Bytes allocated.
    pub alloc: u64,
    /// Bytes that it holds.
    pub space: u64,
    /// Bytes that it holds, less what RAID-Z needs for itself.
    pub dspace: u64,
    /// The size of a device that could replace it.
    pub rsize: u64,
    /// Bytes that it could grow by.
    pub esize: u64,
    /// How many I/Os it did: none, reads, writes, frees, claims, and flushes and trims together.
    pub ops: [u64; 6],
    /// How many bytes they moved, in the same order.
    pub bytes: [u64; 6],
    /// Read errors.
    pub read_errors: u64,
    /// Write errors.
    pub write_errors: u64,
    /// Checksum errors.
    pub checksum_errors: u64,
    /// Errors while initializing.
    pub initialize_errors: u64,
    /// Bytes repaired.
    pub self_healed: u64,
    /// Whether it is being removed.
    pub scan_removing: bool,
    /// Bytes that the current scan processed on it.
    pub scan_processed: u64,
    /// Its fragmentation in percent, or `RLIBZFS_NONE` when it cannot be known.
    pub fragmentation: u64,
    /// Bytes initialized.
    pub initialize_bytes_done: u64,
    /// Bytes to initialize.
    pub initialize_bytes_est: u64,
    /// How far initializing got.
    pub initialize_state: MaybeUninit<rlibzfs_action_state>,
    /// When initializing last changed its state, in seconds since the epoch.
    pub initialize_action_time: u64,
    /// Bytes that the pool's checkpoint holds on it.
    pub checkpoint_space: u64,
    /// Whether a resilver is deferred.
    pub resilver_deferred: bool,
    /// I/Os that took longer than the `zio_slow_io_ms` of the module.
    pub slow_ios: u64,
    /// Errors while trimming.
    pub trim_errors: u64,
    /// Whether the device cannot trim.
    pub trim_notsup: bool,
    /// Bytes trimmed.
    pub trim_bytes_done: u64,
    /// Bytes to trim.
    pub trim_bytes_est: u64,
    /// How far trimming got.
    pub trim_state: MaybeUninit<rlibzfs_action_state>,
    /// When trimming last changed its state, in seconds since the epoch.
    pub trim_action_time: u64,
    /// Bytes rebuilt.
    pub rebuild_processed: u64,
    /// The ashift that it was configured with.
    pub configured_ashift: u64,
    /// The device's logical ashift.
    pub logical_ashift: u64,
    /// The device's physical ashift.
    pub physical_ashift: u64,
    /// Whether nothing is allocated on it any more.
    pub noalloc: bool,
    /// The device's physical size.
    pub pspace: u64,
    /// Direct I/O writes whose checksums did not verify.
    pub dio_verify_errors: u64,
}

give!(VdevStats => rlibzfs_vdev_stats {
    timestamp, state, aux, alloc, space, dspace, rsize, esize, ops, bytes, read_errors, write_errors, checksum_errors,
    initialize_errors, self_healed, scan_removing, scan_processed, fragmentation, initialize_bytes_done,
    initialize_bytes_est, initialize_state, initialize_action_time, checkpoint_space, resilver_deferred, slow_ios,
    trim_errors, trim_notsup, trim_bytes_done, trim_bytes_est, trim_state, trim_action_time, rebuild_processed,
    configured_ashift, logical_ashift, physical_ashift, noalloc, pspace, dio_verify_errors,
} with { health: VdevStats::health });

/// How often each range of values occurred. Entry `i` counts what was from 2^`i` up to 2^(`i` + 1), but the first entry
/// also what was smaller, and the last what was larger.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_histogram {
    /// The counts.
    pub items: *const u64,
    /// How many there are.
    pub count: usize,
}

impl Give for Vec<u64> {
    type C = rlibzfs_histogram;

    fn give(&self, arena: &mut Arena) -> rlibzfs_histogram {
        let (items, count) = array(self, arena);
        rlibzfs_histogram { items, count }
    }
}

/// The I/Os of a class that ZFS queues apart from the others. A histogram counts those that succeeded since the pool
/// was imported.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_io_class_stats {
    /// How many wait in the queue.
    pub pending: u64,
    /// How many the device works on.
    pub active: u64,
    /// By the nanoseconds that they waited in the queue.
    pub queue_wait: rlibzfs_histogram,
    /// Those issued on their own, by their bytes.
    pub individual_sizes: rlibzfs_histogram,
    /// Those that the queue put together from several, by their bytes.
    pub aggregated_sizes: rlibzfs_histogram,
}

give!(IoClassStats => rlibzfs_io_class_stats { pending, active, queue_wait, individual_sizes, aggregated_sizes });

/// The queues of a vdev's I/O as they were when the kernel answered, and histograms of the I/Os that succeeded since
/// the pool was imported.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_vdev_io_stats {
    /// Synchronous reads.
    pub sync_read: rlibzfs_io_class_stats,
    /// Synchronous writes.
    pub sync_write: rlibzfs_io_class_stats,
    /// Asynchronous reads.
    pub async_read: rlibzfs_io_class_stats,
    /// Asynchronous writes.
    pub async_write: rlibzfs_io_class_stats,
    /// The I/Os of scrubs and resilvers.
    pub scrub: rlibzfs_io_class_stats,
    /// Trims.
    pub trim: rlibzfs_io_class_stats,
    /// The I/Os of sequential rebuilds.
    pub rebuild: rlibzfs_io_class_stats,
    /// Reads by the nanoseconds from when they were queued until they were done.
    pub read_total_wait: rlibzfs_histogram,
    /// Writes by the nanoseconds from when they were queued until they were done.
    pub write_total_wait: rlibzfs_histogram,
    /// Reads by the nanoseconds that the device took.
    pub read_disk_wait: rlibzfs_histogram,
    /// Writes by the nanoseconds that the device took.
    pub write_disk_wait: rlibzfs_histogram,
}

give!(VdevIoStats => rlibzfs_vdev_io_stats {
    sync_read, sync_write, async_read, async_write, scrub, trim, rebuild, read_total_wait, write_total_wait,
    read_disk_wait, write_disk_wait,
});

/// The last or current sequential rebuild of a top-level vdev. Times are in seconds since the epoch.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_rebuild_stats {
    /// How far it got.
    pub state: MaybeUninit<rlibzfs_rebuild_state>,
    /// When it started.
    pub start_time: u64,
    /// When it ended.
    pub end_time: u64,
    /// Milliseconds that it ran.
    pub scan_time_ms: u64,
    /// Allocated bytes that it scanned.
    pub bytes_scanned: u64,
    /// Bytes that it read.
    pub bytes_issued: u64,
    /// Bytes that it rebuilt.
    pub bytes_rebuilt: u64,
    /// Bytes that it has to scan.
    pub bytes_est: u64,
    /// Errors that it met.
    pub errors: u64,
    /// Milliseconds that the current pass ran.
    pub pass_time_ms: u64,
    /// Bytes that the current pass scanned.
    pub pass_bytes_scanned: u64,
    /// Bytes that the current pass rebuilt.
    pub pass_bytes_issued: u64,
    /// Bytes that the current pass skipped.
    pub pass_bytes_skipped: u64,
}

give!(RebuildStats => rlibzfs_rebuild_stats {
    state, start_time, end_time, scan_time_ms, bytes_scanned, bytes_issued, bytes_rebuilt, bytes_est, errors,
    pass_time_ms, pass_bytes_scanned, pass_bytes_issued, pass_bytes_skipped,
});

/// A vdev in a pool's configuration.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_vdev {
    /// The name that `zpool status` gives it, such as `mirror-0` or `sda1`, or `root-0` for the root of the tree.
    pub name: *const c_char,
    /// The type, such as `root`, `mirror`, `raidz`, `draid`, `disk`, `file`, `spare`, `replacing`, `hole` or
    /// `indirect`.
    pub vdev_type: *const c_char,
    /// The type with its layout, such as `raidz2` or `draid2:4d:6c:0s`, and otherwise as `vdev_type`.
    pub type_name: *const c_char,
    /// The class of a top-level vdev, hot spare or cache device.
    pub vdev_class: rlibzfs_vdev_class,
    /// The position among its siblings.
    pub id: u64,
    /// The GUID.
    pub guid: u64,
    /// The path of a device, or NULL.
    pub path: *const c_char,
    /// The device id of a device, or NULL.
    pub devid: *const c_char,
    /// The physical path of a device, or NULL.
    pub phys_path: *const c_char,
    /// The path of a device's enclosure slot in sysfs, or NULL.
    pub enc_sysfs_path: *const c_char,
    /// Whether ZFS partitioned the whole disk.
    pub whole_disk: bool,
    /// Whether a top-level vdev is a log device.
    pub is_log: bool,
    /// Whether a top-level vdev is the hole that a removed log device left.
    pub is_hole: bool,
    /// The allocation class of a top-level vdev, `log`, `special` or `dedup`, or NULL.
    pub alloc_bias: *const c_char,
    /// The parity of a RAID-Z or dRAID vdev.
    pub nparity: u64,
    /// The data disks in each redundancy group of a dRAID vdev.
    pub draid_ndata: u64,
    /// The distributed spares of a dRAID vdev.
    pub draid_nspares: u64,
    /// The redundancy groups of a dRAID vdev.
    pub draid_ngroups: u64,
    /// The GUID of its top-level vdev, which for a distributed spare is the dRAID vdev that it belongs to.
    pub top_guid: u64,
    /// The ashift of a top-level vdev.
    pub ashift: u64,
    /// The size of a top-level vdev that can be allocated.
    pub asize: u64,
    /// Whether the device was missing when the pool was imported.
    pub not_present: bool,
    /// Whether an administrator took it offline.
    pub offline: bool,
    /// Whether it is faulted across imports.
    pub faulted: bool,
    /// Whether it is degraded across imports.
    pub degraded: bool,
    /// Whether it was removed.
    pub removed: bool,
    /// Whether it is a hot spare in use.
    pub is_spare: bool,
    /// Whether it is a spare that will be detached once the vdev that it replaced is back.
    pub unspare: bool,
    /// Whether nothing is allocated on the top-level vdev any more.
    pub non_allocating: bool,
    /// Whether the top-level vdev is being removed.
    pub removing: bool,
    /// Whether the RAID-Z vdev is being expanded.
    pub raidz_expanding: bool,
    /// The transaction group that a resilver of it started in.
    pub resilver_txg: u64,
    /// The transaction group that a rebuild of it started in.
    pub rebuild_txg: u64,
    /// The statistics, or NULL in a label.
    pub stats: *const rlibzfs_vdev_stats,
    /// The queues and histograms of its I/O, or NULL unless `RLIBZFS_POOL_IO_STATS` was asked for.
    pub io_stats: *const rlibzfs_vdev_io_stats,
    /// The last or current sequential rebuild of a top-level vdev, or NULL.
    pub rebuild: *const rlibzfs_rebuild_stats,
    /// The vdevs beneath it.
    pub children: *const rlibzfs_vdev,
    /// How many there are, which is 0 for a device.
    pub num_children: usize,
}

/// How `name` names a vdev.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_vdev_name_args {
    /// Names a device after the path that its symbolic links lead to.
    pub follow_links: MaybeUninit<bool>,
    /// Names a disk by its whole path, such as `/dev/sda1` rather than `sda1`.
    pub full_path: MaybeUninit<bool>,
}

impl Take<VdevNameArgs> for rlibzfs_vdev_name_args {
    unsafe fn take(self) -> Result<VdevNameArgs, Fail> {
        // SAFETY: as the caller says.
        Ok(unsafe { take!(&raw const self, rlibzfs_vdev_name_args => VdevNameArgs { follow_links, full_path }) })
    }
}

/// What a vdev shows that is not in it: how it is named and which class it is in.
pub(crate) struct Naming<'a> {
    pub(crate) args: &'a VdevNameArgs,
    pub(crate) class: &'a dyn Fn(&Vdev) -> Option<VdevClass>,
}

impl Naming<'_> {
    pub(crate) fn give(&self, vdev: &Vdev, arena: &mut Arena) -> rlibzfs_vdev {
        let name = vdev.name(self.args).give(arena);
        let type_name = vdev.type_name().give(arena);
        let vdev_class = (self.class)(vdev).give(arena);
        let (children, num_children) = self.array(&vdev.children, arena);
        convert!(vdev, arena, Vdev {
            vdev_type, id, guid, path, devid, phys_path, enc_sysfs_path, whole_disk, is_log, is_hole, alloc_bias,
            nparity, draid_ndata, draid_nspares, draid_ngroups, top_guid, ashift, asize, not_present, offline, faulted,
            degraded, removed, is_spare, unspare, non_allocating, removing, raidz_expanding, resilver_txg, rebuild_txg,
            stats, io_stats, rebuild;
            children
        } => rlibzfs_vdev { name, type_name, vdev_class, children, num_children })
    }

    pub(crate) fn array(&self, vdevs: &[Vdev], arena: &mut Arena) -> (*const rlibzfs_vdev, usize) {
        let vdevs: Vec<_> = vdevs.iter().map(|vdev| self.give(vdev, arena)).collect();
        let count = vdevs.len();
        (arena.array(vdevs), count)
    }
}

impl Give for Vdev {
    type C = rlibzfs_vdev;

    fn give(&self, arena: &mut Arena) -> rlibzfs_vdev {
        let naming = Naming {
            args: &VdevNameArgs::default(),
            class: &|_| None,
        };
        naming.give(self, arena)
    }
}

impl GiveStruct for Vdev {}

/// What `rlibzfs_vdev_properties()` reads.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_vdev_properties_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// The GUID of the vdev, which can be the pool's root or any beneath it.
    pub guid: u64,
}

/// Reads the properties of a vdev, as `zpool get all POOL VDEV` shows them.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_vdev_properties(
    zfs: *const rlibzfs,
    args: *const rlibzfs_vdev_properties_args,
) -> *mut rlibzfs_props {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe {
        let args = take!(args, rlibzfs_vdev_properties_args => VdevPropertiesArgs { pool, guid });
        Ok(library(zfs)?.vdev_properties(&args)?)
    })
}

/// A label that ZFS wrote to a device, which says what the device is part of. It is as old as the last change of the
/// pool's configuration that reached the device.
///
/// A hot spare or cache device has only its GUID, its state, the version, its paths and, for a cache device, its
/// ashift.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_vdev_label {
    /// The device's GUID.
    pub guid: u64,
    /// The pool's state when the label was written, or `RLIBZFS_POOL_STATE_SPARE` or `RLIBZFS_POOL_STATE_L2CACHE`.
    pub state: MaybeUninit<rlibzfs_pool_state>,
    /// How many of the device's four labels hold the GUID.
    pub copies: usize,
    /// The pool's version on disk, 5000 once it has feature flags.
    pub version: u64,
    /// The pool's name, or NULL.
    pub pool: *const c_char,
    /// The pool's GUID.
    pub pool_guid: u64,
    /// The transaction group that the label was written in.
    pub txg: u64,
    /// The id of the host that had the pool imported.
    pub hostid: u64,
    /// The name of that host, or NULL.
    pub hostname: *const c_char,
    /// The pool's `comment` property, or NULL.
    pub comment: *const c_char,
    /// The pool's `compatibility` property, or NULL.
    pub compatibility: *const c_char,
    /// The GUID of the top-level vdev that the device is part of.
    pub top_guid: u64,
    /// How many top-level vdevs the pool has, with the holes that removed ones left.
    pub vdev_children: u64,
    /// The top-level vdev that the device is part of, or NULL.
    pub vdev_tree: *const rlibzfs_vdev,
    /// The path of a hot spare or cache device, or NULL. That of any other is in `vdev_tree`.
    pub path: *const c_char,
    /// The device id of a hot spare or cache device, or NULL.
    pub devid: *const c_char,
    /// The physical path of a hot spare or cache device, or NULL.
    pub phys_path: *const c_char,
    /// The ashift of a cache device.
    pub ashift: u64,
}

give!(VdevLabel => rlibzfs_vdev_label {
    guid, state, copies, version, pool, pool_guid, txg, hostid, hostname, comment, compatibility, top_guid,
    vdev_children, vdev_tree, path, devid, phys_path, ashift,
});

/// Reads the label of a device or file, which is open for reading. It returns NULL with `errno` 0 for one that is part
/// of no pool, such as one that was detached.
///
/// ZFS writes to a block device past the page cache, so open one with `O_DIRECT`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_read_vdev_label(device: c_int) -> *mut rlibzfs_vdev_label {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe {
        let device: BorrowedFd<'_> = arg!(device);
        let label = read_vdev_label(device)?;
        Ok(label.map(|label| Owned::new(|arena| label.give(arena)).into_raw()))
    })
}

/// Clears the labels of a device or file, which is open for reading and writing, as `zpool labelclear -f` does, so that
/// no pool is found on it. `num_cleared` gets how many of its four labels it cleared. It leaves anything that is no
/// label of ZFS as it is, but does not check whether a pool uses the device. Open a block device with `O_EXCL`, which
/// fails for one of an imported pool, and with `O_DIRECT`, since ZFS writes to it past the page cache.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_clear_vdev_label(device: c_int, num_cleared: *mut usize) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        answer(num_cleared, || {
            let device: BorrowedFd<'_> = arg!(device);
            Ok(clear_vdev_label(device)?)
        })
    }
}

#[cfg(test)]
mod tests;
