// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::Ioc;

use super::Health;
use super::iostat::VdevIoStats;
use super::vdevs::VdevClass;
use crate::error::Error;

macro_rules! code_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident = $value:expr,)* }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
        pub enum $name {
            $($(#[$vmeta])* $variant,)*
            /// A value this crate does not know.
            Other(u64),
        }

        impl $name {
            pub(crate) fn from_code(code: u64) -> Self {
                match code {
                    $($value => Self::$variant,)*
                    other => Self::Other(other),
                }
            }

            /// The kernel's number for the value.
            pub fn code(self) -> u64 {
                match self {
                    $(Self::$variant => $value,)*
                    Self::Other(code) => code,
                }
            }
        }
    };
}

code_enum! {
    /// The state of a vdev (`vdev_state_t`, `include/sys/fs/zfs.h`).
    VdevState {
        /// Not yet opened.
        Unknown = 0,
        /// Closed.
        Closed = 1,
        /// Taken offline by an administrator.
        Offline = 2,
        /// Removed from the system.
        Removed = 3,
        /// Could not be opened, for the reason in [`VdevAux`].
        CantOpen = 4,
        /// Faulted by too many errors or by an administrator.
        Faulted = 5,
        /// Working, but its redundancy is reduced.
        Degraded = 6,
        /// Working.
        Healthy = 7,
    }
}

impl VdevState {
    /// The name of the state's `VDEV_STATE_` constant without the prefix, such as `CANT_OPEN`, but `ONLINE` for
    /// [`VdevState::Healthy`], as `zpool status` and truenas_pylibzfs name it. `None` for a state this crate does not
    /// know.
    pub fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::Unknown => "UNKNOWN",
            Self::Closed => "CLOSED",
            Self::Offline => "OFFLINE",
            Self::Removed => "REMOVED",
            Self::CantOpen => "CANT_OPEN",
            Self::Faulted => "FAULTED",
            Self::Degraded => "DEGRADED",
            Self::Healthy => "ONLINE",
            Self::Other(_) => return None,
        })
    }
}

code_enum! {
    /// Why a vdev is in its state (`vdev_aux_t`, `include/sys/fs/zfs.h`).
    VdevAux {
        /// No reason.
        None = 0,
        /// The device could not be opened.
        OpenFailed = 1,
        /// The data on it is corrupt.
        CorruptData = 2,
        /// Too few children are working.
        NoReplicas = 3,
        /// The GUID sum of the vdevs does not match the label.
        BadGuidSum = 4,
        /// The device is too small.
        TooSmall = 5,
        /// The label is bad.
        BadLabel = 6,
        /// The on-disk version is newer than the module's.
        VersionNewer = 7,
        /// The on-disk version is older than the module supports.
        VersionOlder = 8,
        /// The pool uses features the module does not support.
        UnsupFeat = 9,
        /// A hot spare took its place.
        Spared = 10,
        /// Too many errors.
        ErrExceeded = 11,
        /// I/O failed.
        IoFailure = 12,
        /// The intent log could not be read.
        BadLog = 13,
        /// Faulted from outside ZFS.
        External = 14,
        /// The vdev was split off into another pool.
        SplitPool = 15,
        /// The vdev's ashift is not valid.
        BadAshift = 16,
        /// Faulted from outside ZFS, across imports.
        ExternalPersist = 17,
        /// The pool is active on another host.
        Active = 18,
        /// Every child is offline.
        ChildrenOffline = 19,
        /// The ashift is larger than the pool allows.
        AshiftTooBig = 20,
    }
}

code_enum! {
    /// The state of a pool in its configuration (`pool_state_t`, `include/sys/fs/zfs.h`).
    PoolState {
        /// Imported.
        Active = 0,
        /// Exported.
        Exported = 1,
        /// Destroyed.
        Destroyed = 2,
        /// A hot spare's label.
        Spare = 3,
        /// A cache device's label.
        L2cache = 4,
        /// Being created.
        Uninitialized = 5,
        /// Could not be opened.
        Unavail = 6,
        /// Possibly imported on another host.
        PotentiallyActive = 7,
    }
}

code_enum! {
    /// What a scan does (`pool_scan_func_t`, `include/sys/fs/zfs.h`).
    ScanFunc {
        /// Nothing.
        None = 0,
        /// A scrub.
        Scrub = 1,
        /// A resilver.
        Resilver = 2,
        /// A scrub of the blocks in the error log.
        ErrorScrub = 3,
    }
}

impl ScanFunc {
    /// The name of the function's `POOL_SCAN_` constant without the prefix, such as `SCRUB`, as truenas_pylibzfs
    /// names it. `None` for a function this crate does not know.
    pub fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::None => "NONE",
            Self::Scrub => "SCRUB",
            Self::Resilver => "RESILVER",
            Self::ErrorScrub => "ERRORSCRUB",
            Self::Other(_) => return None,
        })
    }
}

code_enum! {
    /// How far a scan got (`dsl_scan_state_t`, `include/sys/fs/zfs.h`).
    ScanState {
        /// It never ran.
        None = 0,
        /// It is running.
        Scanning = 1,
        /// It finished.
        Finished = 2,
        /// It was canceled.
        Canceled = 3,
        /// It is scrubbing the blocks in the error log.
        ErrorScrubbing = 4,
    }
}

impl ScanState {
    /// The name of the state's `DSS_` constant without the prefix, such as `SCANNING`, as truenas_pylibzfs names it.
    /// `None` for a state this crate does not know.
    pub fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::None => "NONE",
            Self::Scanning => "SCANNING",
            Self::Finished => "FINISHED",
            Self::Canceled => "CANCELED",
            Self::ErrorScrubbing => "ERRORSCRUBBING",
            Self::Other(_) => return None,
        })
    }
}

code_enum! {
    /// How far initializing or trimming a vdev got (`vdev_initializing_state_t` and `vdev_trim_state_t`,
    /// `include/sys/fs/zfs.h`).
    ActionState {
        /// It never ran.
        None = 0,
        /// It is running.
        Active = 1,
        /// It was canceled.
        Canceled = 2,
        /// It is suspended.
        Suspended = 3,
        /// It finished.
        Complete = 4,
    }
}

code_enum! {
    /// How far a sequential rebuild got (`vdev_rebuild_state_t`, `include/sys/fs/zfs.h`).
    RebuildState {
        /// It never ran.
        None = 0,
        /// It is running.
        Active = 1,
        /// It was canceled.
        Canceled = 2,
        /// It finished.
        Complete = 3,
    }
}

code_enum! {
    /// The state of a pool's checkpoint (`checkpoint_state_t`, `include/sys/fs/zfs.h`).
    CheckpointState {
        /// There is none.
        None = 0,
        /// It exists.
        Exists = 1,
        /// It is being discarded.
        Discarding = 2,
    }
}

const BAD: &str = "a pool configuration that does not have the form of its type";

pub(crate) fn bad(ioc: Ioc) -> Error {
    Error::BadReply { ioc, what: BAD }
}

pub(crate) fn num(ioc: Ioc, value: &NvValue) -> Result<u64, Error> {
    match value {
        NvValue::Uint64(n) => Ok(*n),
        _ => Err(bad(ioc)),
    }
}

fn text(ioc: Ioc, value: &NvValue) -> Result<String, Error> {
    match value {
        NvValue::String(s) => s.to_str().map(str::to_owned).map_err(|_| bad(ioc)),
        _ => Err(bad(ioc)),
    }
}

struct Words<'a>(&'a [u64]);

impl Words<'_> {
    fn at(&self, i: usize) -> u64 {
        self.0.get(i).copied().unwrap_or(0)
    }

    fn flag(&self, i: usize) -> bool {
        self.at(i) != 0
    }
}

fn words(ioc: Ioc, value: &NvValue, at_least: usize) -> Result<Words<'_>, Error> {
    match value {
        NvValue::Uint64Array(words) if words.len() >= at_least => Ok(Words(words)),
        _ => Err(bad(ioc)),
    }
}

/// The statistics of a vdev (`vdev_stat_t`, `include/sys/fs/zfs.h`). The byte counts are of the vdev's own space,
/// and the operation and byte arrays are indexed by `zio_type_t`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct VdevStats {
    /// Nanoseconds since the vdev was loaded.
    pub timestamp: u64,
    /// The state.
    pub state: VdevState,
    /// Why it is in its state.
    pub aux: VdevAux,
    /// Bytes allocated.
    pub alloc: u64,
    /// Bytes it holds.
    pub space: u64,
    /// Bytes it holds, deflated for RAID-Z overhead.
    pub dspace: u64,
    /// The size of a device that could replace it.
    pub rsize: u64,
    /// Bytes it could grow by.
    pub esize: u64,
    /// Operations, by I/O type.
    pub ops: [u64; 6],
    /// Bytes moved, by I/O type.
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
    /// Whether the vdev is being removed.
    pub scan_removing: bool,
    /// Bytes the current scan processed on it.
    pub scan_processed: u64,
    /// Fragmentation in percent, or `u64::MAX` when it cannot be known.
    pub fragmentation: u64,
    /// Bytes initialized.
    pub initialize_bytes_done: u64,
    /// Bytes to initialize.
    pub initialize_bytes_est: u64,
    /// How far initializing got.
    pub initialize_state: ActionState,
    /// When initializing last changed state, in seconds since the epoch.
    pub initialize_action_time: u64,
    /// Bytes the checkpoint holds on it.
    pub checkpoint_space: u64,
    /// Whether a resilver is deferred.
    pub resilver_deferred: bool,
    /// I/Os slower than the `zio_slow_io_ms` of the module.
    pub slow_ios: u64,
    /// Errors while trimming.
    pub trim_errors: u64,
    /// Whether the device does not support trimming.
    pub trim_notsup: bool,
    /// Bytes trimmed.
    pub trim_bytes_done: u64,
    /// Bytes to trim.
    pub trim_bytes_est: u64,
    /// How far trimming got.
    pub trim_state: ActionState,
    /// When trimming last changed state, in seconds since the epoch.
    pub trim_action_time: u64,
    /// Bytes rebuilt.
    pub rebuild_processed: u64,
    /// The ashift the vdev was configured with.
    pub configured_ashift: u64,
    /// The device's logical ashift.
    pub logical_ashift: u64,
    /// The device's physical ashift.
    pub physical_ashift: u64,
    /// Whether allocations on it are halted.
    pub noalloc: bool,
    /// The device's physical size.
    pub pspace: u64,
    /// Direct I/O writes whose checksums failed verification.
    pub dio_verify_errors: u64,
}

const VDEV_STAT_WORDS: usize = 48;

impl VdevStats {
    /// The vdev's state as `zpool status` names it (`zpool_state_to_name`, `lib/libzfs/libzfs_pool.c`).
    pub fn health(&self) -> Health {
        Health::of(self.state, self.aux)
    }

    fn new(ioc: Ioc, value: &NvValue) -> Result<Self, Error> {
        let w = words(ioc, value, VDEV_STAT_WORDS)?;
        let array = |at: usize| -> [u64; 6] { std::array::from_fn(|i| w.at(at + i)) };
        Ok(Self {
            timestamp: w.at(0),
            state: VdevState::from_code(w.at(1)),
            aux: VdevAux::from_code(w.at(2)),
            alloc: w.at(3),
            space: w.at(4),
            dspace: w.at(5),
            rsize: w.at(6),
            esize: w.at(7),
            ops: array(8),
            bytes: array(14),
            read_errors: w.at(20),
            write_errors: w.at(21),
            checksum_errors: w.at(22),
            initialize_errors: w.at(23),
            self_healed: w.at(24),
            scan_removing: w.flag(25),
            scan_processed: w.at(26),
            fragmentation: w.at(27),
            initialize_bytes_done: w.at(28),
            initialize_bytes_est: w.at(29),
            initialize_state: ActionState::from_code(w.at(30)),
            initialize_action_time: w.at(31),
            checkpoint_space: w.at(32),
            resilver_deferred: w.flag(33),
            slow_ios: w.at(34),
            trim_errors: w.at(35),
            trim_notsup: w.flag(36),
            trim_bytes_done: w.at(37),
            trim_bytes_est: w.at(38),
            trim_state: ActionState::from_code(w.at(39)),
            trim_action_time: w.at(40),
            rebuild_processed: w.at(41),
            configured_ashift: w.at(42),
            logical_ashift: w.at(43),
            physical_ashift: w.at(44),
            noalloc: w.flag(45),
            pspace: w.at(46),
            dio_verify_errors: w.at(47),
        })
    }
}

/// The last or current scrub or resilver of a pool (`pool_scan_stat_t`, `include/sys/fs/zfs.h`). Times are in
/// seconds since the epoch.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct ScanStats {
    /// What the scan does.
    pub func: ScanFunc,
    /// How far it got.
    pub state: ScanState,
    /// When it started.
    pub start_time: u64,
    /// When it ended.
    pub end_time: u64,
    /// Bytes it has to scan.
    pub to_examine: u64,
    /// Bytes the scanner found.
    pub examined: u64,
    /// Bytes it skipped.
    pub skipped: u64,
    /// Bytes it repaired or resilvered.
    pub processed: u64,
    /// Errors it met.
    pub errors: u64,
    /// Bytes found in the current pass.
    pub pass_exam: u64,
    /// When the current pass started.
    pub pass_start: u64,
    /// When a paused scrub was paused, or 0.
    pub pass_scrub_pause: u64,
    /// Seconds the scrub has spent paused in the current pass.
    pub pass_scrub_spent_paused: u64,
    /// Bytes issued in the current pass.
    pub pass_issued: u64,
    /// Bytes issued.
    pub issued: u64,
    /// What the last error scrub did.
    pub error_scrub_func: ScanFunc,
    /// How far it got.
    pub error_scrub_state: ScanState,
    /// When it started.
    pub error_scrub_start: u64,
    /// When it ended.
    pub error_scrub_end: u64,
    /// Error blocks it issued I/O for.
    pub error_scrub_examined: u64,
    /// Error blocks left to issue I/O for.
    pub error_scrub_to_be_examined: u64,
    /// When a paused error scrub was paused, or 0.
    pub pass_error_scrub_pause: u64,
}

impl ScanStats {
    fn new(ioc: Ioc, value: &NvValue) -> Result<Self, Error> {
        let w = words(ioc, value, 22)?;
        Ok(Self {
            func: ScanFunc::from_code(w.at(0)),
            state: ScanState::from_code(w.at(1)),
            start_time: w.at(2),
            end_time: w.at(3),
            to_examine: w.at(4),
            examined: w.at(5),
            skipped: w.at(6),
            processed: w.at(7),
            errors: w.at(8),
            pass_exam: w.at(9),
            pass_start: w.at(10),
            pass_scrub_pause: w.at(11),
            pass_scrub_spent_paused: w.at(12),
            pass_issued: w.at(13),
            issued: w.at(14),
            error_scrub_func: ScanFunc::from_code(w.at(15)),
            error_scrub_state: ScanState::from_code(w.at(16)),
            error_scrub_start: w.at(17),
            error_scrub_end: w.at(18),
            error_scrub_examined: w.at(19),
            error_scrub_to_be_examined: w.at(20),
            pass_error_scrub_pause: w.at(21),
        })
    }

    /// How much of a running scan is done, in percent, as `zpool status` reckons it: what it issued of what there is
    /// to examine, less what it skipped. `None` unless the scan is running and has something to issue.
    pub fn percent_done(&self) -> Option<f64> {
        let total = self.to_examine.checked_sub(self.skipped).filter(|&total| total != 0)?;
        (self.state == ScanState::Scanning).then(|| 100.0 * self.issued as f64 / total as f64)
    }
}

/// The last or current removal of a top-level vdev (`pool_removal_stat_t`, `include/sys/fs/zfs.h`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct RemovalStats {
    /// How far it got.
    pub state: ScanState,
    /// The id of the vdev being removed.
    pub removing_vdev: u64,
    /// When it started, in seconds since the epoch.
    pub start_time: u64,
    /// When it ended, in seconds since the epoch.
    pub end_time: u64,
    /// Bytes it has to copy.
    pub to_copy: u64,
    /// Bytes it copied.
    pub copied: u64,
    /// Bytes of memory the mappings of every removed vdev take.
    pub mapping_memory: u64,
}

impl RemovalStats {
    fn new(ioc: Ioc, value: &NvValue) -> Result<Self, Error> {
        let w = words(ioc, value, 7)?;
        Ok(Self {
            state: ScanState::from_code(w.at(0)),
            removing_vdev: w.at(1),
            start_time: w.at(2),
            end_time: w.at(3),
            to_copy: w.at(4),
            copied: w.at(5),
            mapping_memory: w.at(6),
        })
    }
}

/// A pool's checkpoint (`pool_checkpoint_stat_t`, `include/sys/fs/zfs.h`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct CheckpointStats {
    /// Its state.
    pub state: CheckpointState,
    /// When it was taken or its discard started, in seconds since the epoch.
    pub start_time: u64,
    /// Bytes it holds.
    pub space: u64,
}

impl CheckpointStats {
    fn new(ioc: Ioc, value: &NvValue) -> Result<Self, Error> {
        let w = words(ioc, value, 3)?;
        Ok(Self {
            state: CheckpointState::from_code(w.at(0)),
            start_time: w.at(1),
            space: w.at(2),
        })
    }
}

/// The last or current sequential rebuild of a top-level vdev (`vdev_rebuild_stat_t`, `include/sys/fs/zfs.h`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct RebuildStats {
    /// How far it got.
    pub state: RebuildState,
    /// When it started, in seconds since the epoch.
    pub start_time: u64,
    /// When it ended, in seconds since the epoch.
    pub end_time: u64,
    /// Milliseconds it ran.
    pub scan_time_ms: u64,
    /// Allocated bytes it scanned.
    pub bytes_scanned: u64,
    /// Bytes it read.
    pub bytes_issued: u64,
    /// Bytes it rebuilt.
    pub bytes_rebuilt: u64,
    /// Bytes it has to scan.
    pub bytes_est: u64,
    /// Errors it met.
    pub errors: u64,
    /// Milliseconds the current pass ran.
    pub pass_time_ms: u64,
    /// Bytes the current pass scanned.
    pub pass_bytes_scanned: u64,
    /// Bytes the current pass rebuilt.
    pub pass_bytes_issued: u64,
    /// Bytes the current pass skipped.
    pub pass_bytes_skipped: u64,
}

impl RebuildStats {
    fn new(ioc: Ioc, value: &NvValue) -> Result<Self, Error> {
        let w = words(ioc, value, 13)?;
        Ok(Self {
            state: RebuildState::from_code(w.at(0)),
            start_time: w.at(1),
            end_time: w.at(2),
            scan_time_ms: w.at(3),
            bytes_scanned: w.at(4),
            bytes_issued: w.at(5),
            bytes_rebuilt: w.at(6),
            bytes_est: w.at(7),
            errors: w.at(8),
            pass_time_ms: w.at(9),
            pass_bytes_scanned: w.at(10),
            pass_bytes_issued: w.at(11),
            pass_bytes_skipped: w.at(12),
        })
    }
}

/// The last or current expansion of a RAID-Z vdev (`pool_raidz_expand_stat_t`, `include/sys/fs/zfs.h`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct RaidzExpandStats {
    /// How far it got.
    pub state: ScanState,
    /// The id of the vdev being expanded.
    pub expanding_vdev: u64,
    /// When it started, in seconds since the epoch.
    pub start_time: u64,
    /// When it ended, in seconds since the epoch.
    pub end_time: u64,
    /// Bytes it has to move.
    pub to_reflow: u64,
    /// Bytes it moved.
    pub reflowed: u64,
    /// Whether it waits for a resilver.
    pub waiting_for_resilver: bool,
}

impl RaidzExpandStats {
    fn new(ioc: Ioc, value: &NvValue) -> Result<Self, Error> {
        let w = words(ioc, value, 7)?;
        Ok(Self {
            state: ScanState::from_code(w.at(0)),
            expanding_vdev: w.at(1),
            start_time: w.at(2),
            end_time: w.at(3),
            to_reflow: w.at(4),
            reflowed: w.at(5),
            waiting_for_resilver: w.flag(6),
        })
    }
}

/// A vdev in a pool's configuration (`vdev_config_generate`, `module/zfs/vdev_label.c`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct Vdev {
    /// The type, such as `root`, `mirror`, `raidz`, `draid`, `disk`, `file`, `spare`, `replacing`, `hole` or
    /// `indirect`.
    pub vdev_type: String,
    /// The position among its siblings.
    pub id: u64,
    /// The GUID.
    pub guid: u64,
    /// The device path of a leaf.
    pub path: Option<PathBuf>,
    /// The device id of a leaf.
    pub devid: Option<OsString>,
    /// The physical path of a leaf.
    pub phys_path: Option<OsString>,
    /// The sysfs path of a leaf's enclosure slot.
    pub enc_sysfs_path: Option<PathBuf>,
    /// Whether ZFS partitioned the whole disk.
    pub whole_disk: bool,
    /// Whether a top-level vdev is a log device.
    pub is_log: bool,
    /// Whether the top-level vdev is a hole that a removed log device left.
    pub is_hole: bool,
    /// The allocation class of a top-level vdev: `log`, `special` or `dedup`.
    pub alloc_bias: Option<String>,
    /// The parity of a RAID-Z or dRAID vdev.
    pub nparity: Option<u64>,
    /// The data disks per redundancy group of a dRAID vdev.
    pub draid_ndata: Option<u64>,
    /// The distributed spares of a dRAID vdev.
    pub draid_nspares: Option<u64>,
    /// The redundancy groups of a dRAID vdev.
    pub draid_ngroups: Option<u64>,
    /// The GUID of its top-level vdev, which for a distributed spare is the dRAID vdev that it belongs to.
    pub top_guid: Option<u64>,
    /// The ashift of a top-level vdev.
    pub ashift: Option<u64>,
    /// The allocatable size of a top-level vdev.
    pub asize: Option<u64>,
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
    /// Whether it is a spare that will be detached once the vdev it replaced is back.
    pub unspare: bool,
    /// Whether allocations on the top-level vdev are halted.
    pub non_allocating: bool,
    /// Whether the top-level vdev is being removed.
    pub removing: bool,
    /// Whether the RAID-Z vdev is being expanded.
    pub raidz_expanding: bool,
    /// The transaction group a resilver of the vdev started in.
    pub resilver_txg: Option<u64>,
    /// The transaction group a rebuild of the vdev started in.
    pub rebuild_txg: Option<u64>,
    /// The statistics.
    pub stats: Option<VdevStats>,
    /// The queues and histograms of its I/O, when [`PoolMask::IO_STATS`](super::PoolMask::IO_STATS) was asked for.
    pub io_stats: Option<Box<VdevIoStats>>,
    /// The last or current sequential rebuild of a top-level vdev.
    pub rebuild: Option<RebuildStats>,
    /// The children.
    pub children: Vec<Vdev>,
}

impl Vdev {
    fn new(ioc: Ioc, list: &NvList, io_stats: bool, depth: usize) -> Result<(Self, Extra), Error> {
        if depth > 64 {
            return Err(bad(ioc));
        }
        let mut vdev = Self::default();
        let mut extra = Extra::default();
        let bytes = |value: &NvValue| match value {
            NvValue::String(s) => Ok(OsStr::from_bytes(s.to_bytes()).to_owned()),
            _ => Err(bad(ioc)),
        };
        let vdevs = |value: &NvValue| -> Result<Vec<Vdev>, Error> {
            match value {
                NvValue::NvlistArray(lists) => lists
                    .iter()
                    .map(|list| Ok(Self::new(ioc, list, io_stats, depth + 1)?.0))
                    .collect(),
                _ => Err(bad(ioc)),
            }
        };
        let mut saw_type = false;
        for pair in list {
            let value = pair.value();
            match pair.name().to_bytes() {
                b"type" => {
                    vdev.vdev_type = text(ioc, value)?;
                    saw_type = true;
                }
                b"id" => vdev.id = num(ioc, value)?,
                b"guid" => vdev.guid = num(ioc, value)?,
                b"path" => vdev.path = Some(bytes(value)?.into()),
                b"devid" => vdev.devid = Some(bytes(value)?),
                b"phys_path" => vdev.phys_path = Some(bytes(value)?),
                b"vdev_enc_sysfs_path" => vdev.enc_sysfs_path = Some(bytes(value)?.into()),
                b"whole_disk" => vdev.whole_disk = num(ioc, value)? != 0,
                b"is_log" => vdev.is_log = num(ioc, value)? != 0,
                b"is_hole" => vdev.is_hole = num(ioc, value)? != 0,
                b"alloc_bias" => vdev.alloc_bias = Some(text(ioc, value)?),
                b"nparity" => vdev.nparity = Some(num(ioc, value)?),
                b"draid_ndata" => vdev.draid_ndata = Some(num(ioc, value)?),
                b"draid_nspares" => vdev.draid_nspares = Some(num(ioc, value)?),
                b"draid_ngroups" => vdev.draid_ngroups = Some(num(ioc, value)?),
                b"top_guid" => vdev.top_guid = Some(num(ioc, value)?),
                b"ashift" => vdev.ashift = Some(num(ioc, value)?),
                b"asize" => vdev.asize = Some(num(ioc, value)?),
                b"not_present" => vdev.not_present = num(ioc, value)? != 0,
                b"offline" => vdev.offline = num(ioc, value)? != 0,
                b"faulted" => vdev.faulted = num(ioc, value)? != 0,
                b"degraded" => vdev.degraded = num(ioc, value)? != 0,
                b"removed" => vdev.removed = num(ioc, value)? != 0,
                b"is_spare" => vdev.is_spare = num(ioc, value)? != 0,
                b"unspare" => vdev.unspare = num(ioc, value)? != 0,
                b"non_allocating" => vdev.non_allocating = num(ioc, value)? != 0,
                b"removing" => vdev.removing = num(ioc, value)? != 0,
                b"raidz_expanding" => vdev.raidz_expanding = true,
                b"resilver_txg" => vdev.resilver_txg = Some(num(ioc, value)?),
                b"rebuild_txg" => vdev.rebuild_txg = Some(num(ioc, value)?),
                b"vdev_stats" => vdev.stats = Some(VdevStats::new(ioc, value)?),
                b"vdev_stats_ex" if io_stats => vdev.io_stats = Some(Box::new(VdevIoStats::new(ioc, value)?)),
                b"org.openzfs:rebuild_stats" => vdev.rebuild = Some(RebuildStats::new(ioc, value)?),
                b"children" => vdev.children = vdevs(value)?,
                b"spares" => extra.spares = vdevs(value)?,
                b"l2cache" => extra.l2cache = vdevs(value)?,
                b"scan_stats" => extra.scan = Some(ScanStats::new(ioc, value)?),
                b"removal_stats" => extra.removal = Some(RemovalStats::new(ioc, value)?),
                b"checkpoint_stats" => extra.checkpoint = Some(CheckpointStats::new(ioc, value)?),
                b"raidz_expand_stats" => extra.raidz_expand = Some(RaidzExpandStats::new(ioc, value)?),
                _ => {}
            }
        }
        if !saw_type {
            return Err(bad(ioc));
        }
        Ok((vdev, extra))
    }

    /// The vdev tree of a label, which no ioctl returned, or `None` for one that cannot be read.
    pub(crate) fn of_label(list: &NvList) -> Option<Self> {
        let (vdev, _) = Self::new(Ioc::PoolStats, list, false, 0).ok()?;
        Some(vdev)
    }

    /// The vdev and every vdev beneath it, depth first.
    pub fn iter(&self) -> impl Iterator<Item = &Vdev> {
        let mut stack = vec![self];
        std::iter::from_fn(move || {
            let vdev = stack.pop()?;
            stack.extend(vdev.children.iter().rev());
            Some(vdev)
        })
    }

    /// Whether the vdev has no children.
    pub fn is_leaf(&self) -> bool {
        self.children.is_empty()
    }
}

#[derive(Default)]
struct Extra {
    spares: Vec<Vdev>,
    l2cache: Vec<Vdev>,
    scan: Option<ScanStats>,
    removal: Option<RemovalStats>,
    checkpoint: Option<CheckpointStats>,
    raidz_expand: Option<RaidzExpandStats>,
}

/// The configuration of a pool, with the statistics of its vdevs (`spa_config_generate`, `module/zfs/spa_config.c`,
/// `spa_get_stats` and `spa_tryimport`, `module/zfs/spa.c`).
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct PoolConfig {
    /// The pool's name.
    pub name: String,
    /// The pool's GUID.
    pub guid: u64,
    /// The pool's state.
    pub state: PoolState,
    /// The on-disk version, 5000 once the pool has feature flags.
    pub version: u64,
    /// The transaction group the configuration was written in.
    pub txg: u64,
    /// The host id recorded when the pool was imported.
    pub hostid: Option<u64>,
    /// The host name recorded when the pool was imported.
    pub hostname: Option<String>,
    /// The `comment` property, when it is set.
    pub comment: Option<String>,
    /// The `compatibility` property, when it is set.
    pub compatibility: Option<String>,
    /// The `bootfs` property of a pool that is not imported, when it is set.
    pub bootfs: Option<String>,
    /// When a pool that is not imported was last written to, in seconds since the epoch.
    pub timestamp: Option<u64>,
    /// The errata the pool is subject to (`zpool_errata_t`).
    pub errata: u64,
    /// The number of entries in the pool's error log.
    pub error_count: Option<u64>,
    /// The failure mode the pool was suspended with, if it is suspended.
    pub suspended: Option<u64>,
    /// Why the pool was suspended (`zio_suspend_reason_t`).
    pub suspended_reason: Option<u64>,
    /// The root of the vdev tree.
    pub vdev_tree: Vdev,
    /// The hot spares.
    pub spares: Vec<Vdev>,
    /// The cache devices.
    pub l2cache: Vec<Vdev>,
    /// The last or current scrub or resilver.
    pub scan: Option<ScanStats>,
    /// The last or current removal of a top-level vdev.
    pub removal: Option<RemovalStats>,
    /// The checkpoint.
    pub checkpoint: Option<CheckpointStats>,
    /// The last or current RAID-Z expansion.
    pub raidz_expand: Option<RaidzExpandStats>,
    /// The GUIDs of the features a module must support to read the pool.
    pub features_for_read: Vec<String>,
    /// The reference count of each enabled feature, by GUID. An enabled feature with a count of 0 is not active.
    pub feature_stats: BTreeMap<String, u64>,
    /// The `load_info` list of a pool that is not imported, or that the kernel could not open, with what the kernel
    /// learned while it tried to load the pool.
    pub load_info: Option<NvList>,
}

impl PoolConfig {
    pub(crate) fn root_stats(&self) -> Result<&VdevStats, Error> {
        self.vdev_tree.stats.as_ref().ok_or(Error::BadReply {
            ioc: Ioc::PoolStats,
            what: "a root vdev without statistics",
        })
    }

    pub(crate) fn new(ioc: Ioc, list: &NvList) -> Result<Self, Error> {
        Self::with(ioc, list, false)
    }

    /// Reads a configuration, with [`Vdev::io_stats`] when `io_stats` is set.
    pub(crate) fn with(ioc: Ioc, list: &NvList, io_stats: bool) -> Result<Self, Error> {
        let mut name = None;
        let mut guid = None;
        let mut state = None;
        let mut version = None;
        let mut txg = 0;
        let (mut hostid, mut hostname) = (None, None);
        let (mut comment, mut compatibility) = (None, None);
        let (mut bootfs, mut timestamp) = (None, None);
        let (mut errata, mut error_count) = (0, None);
        let (mut suspended, mut suspended_reason) = (None, None);
        let mut tree = None;
        let mut features_for_read = Vec::new();
        let mut feature_stats = BTreeMap::new();
        let mut load_info = None;
        for pair in list {
            let value = pair.value();
            match pair.name().to_bytes() {
                b"name" => name = Some(text(ioc, value)?),
                b"pool_guid" => guid = Some(num(ioc, value)?),
                b"state" => state = Some(PoolState::from_code(num(ioc, value)?)),
                b"version" => version = Some(num(ioc, value)?),
                b"txg" => txg = num(ioc, value)?,
                b"hostid" => hostid = Some(num(ioc, value)?),
                b"hostname" => match value {
                    NvValue::String(s) => hostname = Some(s.to_string_lossy().into_owned()),
                    _ => return Err(bad(ioc)),
                },
                b"comment" => comment = Some(text(ioc, value)?),
                b"compatibility" => compatibility = Some(text(ioc, value)?),
                b"bootfs" => bootfs = Some(text(ioc, value)?),
                b"timestamp" => timestamp = Some(num(ioc, value)?),
                b"errata" => errata = num(ioc, value)?,
                b"error_count" => error_count = Some(num(ioc, value)?),
                b"suspended" => suspended = Some(num(ioc, value)?),
                b"suspended_reason" => suspended_reason = Some(num(ioc, value)?),
                b"vdev_tree" => match value {
                    NvValue::Nvlist(root) => tree = Some(Vdev::new(ioc, root, io_stats, 0)?),
                    _ => return Err(bad(ioc)),
                },
                b"features_for_read" => match value {
                    NvValue::Nvlist(features) => {
                        features_for_read = features
                            .iter()
                            .map(|pair| pair.name_str().map(str::to_owned).ok_or_else(|| bad(ioc)))
                            .collect::<Result<_, _>>()?;
                    }
                    _ => return Err(bad(ioc)),
                },
                b"feature_stats" => match value {
                    NvValue::Nvlist(features) => {
                        for pair in features {
                            let name = pair.name_str().ok_or_else(|| bad(ioc))?;
                            feature_stats.insert(name.to_owned(), num(ioc, pair.value())?);
                        }
                    }
                    _ => return Err(bad(ioc)),
                },
                b"load_info" => match value {
                    NvValue::Nvlist(info) => load_info = Some(info.clone()),
                    _ => return Err(bad(ioc)),
                },
                _ => {}
            }
        }
        let (Some(name), Some(guid), Some(state), Some(version), Some((vdev_tree, extra))) =
            (name, guid, state, version, tree)
        else {
            return Err(bad(ioc));
        };
        Ok(Self {
            name,
            guid,
            state,
            version,
            txg,
            hostid,
            hostname,
            comment,
            compatibility,
            bootfs,
            timestamp,
            errata,
            error_count,
            suspended,
            suspended_reason,
            vdev_tree,
            spares: extra.spares,
            l2cache: extra.l2cache,
            scan: extra.scan,
            removal: extra.removal,
            checkpoint: extra.checkpoint,
            raidz_expand: extra.raidz_expand,
            features_for_read,
            feature_stats,
            load_info,
        })
    }

    /// The top-level vdevs of a class, in the configuration's order, as `zpool status` groups them: the hot spares,
    /// the cache devices, or the vdevs of the tree by their log flag and allocation class. A hole that a removed log
    /// device left and an indirect vdev that a removed device left are in no class.
    pub fn vdevs(&self, class: VdevClass) -> impl Iterator<Item = &Vdev> {
        let (vdevs, in_tree) = match class {
            VdevClass::Spare => (&self.spares, false),
            VdevClass::Cache => (&self.l2cache, false),
            _ => (&self.vdev_tree.children, true),
        };
        vdevs
            .iter()
            .filter(move |vdev| !in_tree || top_level_class(vdev) == Some(class))
    }
}

fn top_level_class(vdev: &Vdev) -> Option<VdevClass> {
    if vdev.is_hole {
        return None;
    }
    if vdev.is_log {
        return Some(VdevClass::Log);
    }
    if vdev.vdev_type == "indirect" {
        return None;
    }
    match vdev.alloc_bias.as_deref() {
        None => Some(VdevClass::Storage),
        Some("special") => Some(VdevClass::Special),
        Some("dedup") => Some(VdevClass::Dedup),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests;
