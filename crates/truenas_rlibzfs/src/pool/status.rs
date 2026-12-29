// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fs::File;
use std::io::Read;
use std::os::fd::{AsFd, OwnedFd};
use std::path::Path;

use truenas_nvpair::NvValue;
use truenas_ros::AT_FDCWD;
use truenas_ros::sync_fs::{OFlag, OpenHow, ResolveFlag, openat2};

use crate::error::Error;
use crate::features::{FeatureFlags, features, supported};
use crate::pool::find::strtoull;
use crate::pool::{
    PoolConfig, PoolState, RebuildState, SPA_VERSION_BEFORE_FEATURES, SPA_VERSION_FEATURES, SPA_VERSION_INITIAL,
    ScanFunc, ScanState, Vdev, VdevAux, VdevState, VdevStats,
};

/// Why `zpool status` calls a pool out (`zpool_status_t`, `include/libzfs.h`). [`PoolStatus::code`] is the
/// libzfs value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum PoolStatus {
    /// The cache file is corrupt.
    CorruptCache = 0,
    /// A device is missing, and the pool has the redundancy to go on.
    MissingDevR,
    /// A device is missing, and the pool does not have the redundancy to go on.
    MissingDevNr,
    /// A device's label is corrupt, and the pool has the redundancy to go on.
    CorruptLabelR,
    /// A device's label is corrupt, and the pool does not have the redundancy to go on.
    CorruptLabelNr,
    /// The sum of the vdev GUIDs does not match the label.
    BadGuidSum,
    /// The pool's metadata is corrupt.
    CorruptPool,
    /// The error log has entries.
    CorruptData,
    /// A device is degraded or has errors.
    FailingDev,
    /// The pool's version is newer than the module's.
    VersionNewer,
    /// The pool was last used by another host.
    HostidMismatch,
    /// Multihost protection found the pool active on another host.
    HostidActive,
    /// Multihost protection needs a host id, and the system has none.
    HostidRequired,
    /// I/O is suspended, and waits for the devices to come back.
    IoFailureWait,
    /// I/O is suspended, and new writes fail.
    IoFailureContinue,
    /// I/O is suspended by multihost protection.
    IoFailureMmp,
    /// The intent log could not be read.
    BadLog,
    /// The pool is subject to an erratum, which [`PoolConfig::errata`] names.
    Errata,
    /// The pool uses features the module cannot read.
    UnsupFeatRead,
    /// The pool uses features the module cannot write, so it can only be imported read-only.
    UnsupFeatWrite,
    /// A device is faulted, and the pool has the redundancy to go on.
    FaultedDevR,
    /// A device is faulted, and the pool does not have the redundancy to go on.
    FaultedDevNr,
    /// The pool's version is older than feature flags.
    VersionOlder,
    /// The pool has not enabled every feature that its `compatibility` property allows.
    FeatDisabled,
    /// A resilver is running.
    Resilvering,
    /// A device is offline.
    OfflineDev,
    /// A device was removed.
    RemovedDev,
    /// A sequential rebuild is running.
    Rebuilding,
    /// A sequential rebuild finished after the last scrub, so the pool needs one.
    RebuildScrub,
    /// A vdev's ashift is smaller than the device's physical sector size.
    NonNativeAshift,
    /// The files that the `compatibility` property names could not be read or parsed.
    CompatibilityErr,
    /// The pool enabled features that its `compatibility` property does not allow.
    IncompatibleFeat,
    /// Nothing to report.
    Ok,
}

impl PoolStatus {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 33] = [
        Self::CorruptCache,
        Self::MissingDevR,
        Self::MissingDevNr,
        Self::CorruptLabelR,
        Self::CorruptLabelNr,
        Self::BadGuidSum,
        Self::CorruptPool,
        Self::CorruptData,
        Self::FailingDev,
        Self::VersionNewer,
        Self::HostidMismatch,
        Self::HostidActive,
        Self::HostidRequired,
        Self::IoFailureWait,
        Self::IoFailureContinue,
        Self::IoFailureMmp,
        Self::BadLog,
        Self::Errata,
        Self::UnsupFeatRead,
        Self::UnsupFeatWrite,
        Self::FaultedDevR,
        Self::FaultedDevNr,
        Self::VersionOlder,
        Self::FeatDisabled,
        Self::Resilvering,
        Self::OfflineDev,
        Self::RemovedDev,
        Self::Rebuilding,
        Self::RebuildScrub,
        Self::NonNativeAshift,
        Self::CompatibilityErr,
        Self::IncompatibleFeat,
        Self::Ok,
    ];

    /// The `zpool_status_t` value that libzfs gives the status.
    pub fn code(self) -> u32 {
        self as u32
    }

    /// The message id that `zpool status` shows, such as `ZFS-8000-8A`, for the statuses that have one
    /// (`zfs_msgid_table`, `lib/libzfs/libzfs_status.c`).
    pub fn msgid(self) -> Option<&'static str> {
        Some(match self {
            Self::CorruptCache => "ZFS-8000-14",
            Self::MissingDevR => "ZFS-8000-2Q",
            Self::MissingDevNr => "ZFS-8000-3C",
            Self::CorruptLabelR => "ZFS-8000-4J",
            Self::CorruptLabelNr => "ZFS-8000-5E",
            Self::BadGuidSum => "ZFS-8000-6X",
            Self::CorruptPool => "ZFS-8000-72",
            Self::CorruptData => "ZFS-8000-8A",
            Self::FailingDev => "ZFS-8000-9P",
            Self::VersionNewer => "ZFS-8000-A5",
            Self::HostidMismatch | Self::HostidActive | Self::HostidRequired => "ZFS-8000-EY",
            Self::IoFailureWait => "ZFS-8000-HC",
            Self::IoFailureContinue => "ZFS-8000-JQ",
            Self::IoFailureMmp => "ZFS-8000-MM",
            Self::BadLog => "ZFS-8000-K4",
            Self::Errata => "ZFS-8000-ER",
            _ => return None,
        })
    }

    /// The name of the status's `zpool_status_t` constant (`include/libzfs.h`), such as `ZPOOL_STATUS_FEAT_DISABLED`,
    /// as truenas_pylibzfs names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::CorruptCache => "ZPOOL_STATUS_CORRUPT_CACHE",
            Self::MissingDevR => "ZPOOL_STATUS_MISSING_DEV_R",
            Self::MissingDevNr => "ZPOOL_STATUS_MISSING_DEV_NR",
            Self::CorruptLabelR => "ZPOOL_STATUS_CORRUPT_LABEL_R",
            Self::CorruptLabelNr => "ZPOOL_STATUS_CORRUPT_LABEL_NR",
            Self::BadGuidSum => "ZPOOL_STATUS_BAD_GUID_SUM",
            Self::CorruptPool => "ZPOOL_STATUS_CORRUPT_POOL",
            Self::CorruptData => "ZPOOL_STATUS_CORRUPT_DATA",
            Self::FailingDev => "ZPOOL_STATUS_FAILING_DEV",
            Self::VersionNewer => "ZPOOL_STATUS_VERSION_NEWER",
            Self::HostidMismatch => "ZPOOL_STATUS_HOSTID_MISMATCH",
            Self::HostidActive => "ZPOOL_STATUS_HOSTID_ACTIVE",
            Self::HostidRequired => "ZPOOL_STATUS_HOSTID_REQUIRED",
            Self::IoFailureWait => "ZPOOL_STATUS_IO_FAILURE_WAIT",
            Self::IoFailureContinue => "ZPOOL_STATUS_IO_FAILURE_CONTINUE",
            Self::IoFailureMmp => "ZPOOL_STATUS_IO_FAILURE_MMP",
            Self::BadLog => "ZPOOL_STATUS_BAD_LOG",
            Self::Errata => "ZPOOL_STATUS_ERRATA",
            Self::UnsupFeatRead => "ZPOOL_STATUS_UNSUP_FEAT_READ",
            Self::UnsupFeatWrite => "ZPOOL_STATUS_UNSUP_FEAT_WRITE",
            Self::FaultedDevR => "ZPOOL_STATUS_FAULTED_DEV_R",
            Self::FaultedDevNr => "ZPOOL_STATUS_FAULTED_DEV_NR",
            Self::VersionOlder => "ZPOOL_STATUS_VERSION_OLDER",
            Self::FeatDisabled => "ZPOOL_STATUS_FEAT_DISABLED",
            Self::Resilvering => "ZPOOL_STATUS_RESILVERING",
            Self::OfflineDev => "ZPOOL_STATUS_OFFLINE_DEV",
            Self::RemovedDev => "ZPOOL_STATUS_REMOVED_DEV",
            Self::Rebuilding => "ZPOOL_STATUS_REBUILDING",
            Self::RebuildScrub => "ZPOOL_STATUS_REBUILD_SCRUB",
            Self::NonNativeAshift => "ZPOOL_STATUS_NON_NATIVE_ASHIFT",
            Self::CompatibilityErr => "ZPOOL_STATUS_COMPATIBILITY_ERR",
            Self::IncompatibleFeat => "ZPOOL_STATUS_INCOMPATIBLE_FEAT",
            Self::Ok => "ZPOOL_STATUS_OK",
        }
    }

    /// Whether the status reports errors that an administrator can repair without a restore from backup, such as by
    /// replacing a device, clearing the errors or scrubbing, as truenas_pylibzfs's `ZPOOL_STATUS_RECOVERABLE` groups
    /// the statuses.
    pub fn is_recoverable_error(self) -> bool {
        matches!(
            self,
            Self::MissingDevR
                | Self::CorruptLabelR
                | Self::FaultedDevR
                | Self::CorruptData
                | Self::BadLog
                | Self::IoFailureWait
                | Self::IoFailureContinue
                | Self::FailingDev
        )
    }

    /// Whether the status reports errors that the pool cannot recover from without a restore from backup, as
    /// truenas_pylibzfs's `ZPOOL_STATUS_NONRECOVERABLE` groups the statuses.
    pub fn is_unrecoverable_error(self) -> bool {
        matches!(
            self,
            Self::MissingDevNr
                | Self::CorruptLabelNr
                | Self::CorruptPool
                | Self::VersionNewer
                | Self::UnsupFeatRead
                | Self::FaultedDevNr
                | Self::IoFailureMmp
                | Self::BadGuidSum
        )
    }

    /// Whether the pool's I/O is suspended.
    pub fn is_suspended(self) -> bool {
        matches!(self, Self::IoFailureWait | Self::IoFailureContinue | Self::IoFailureMmp)
    }
}

const ZIO_FAILURE_MODE_CONTINUE: u64 = 1;
const ZIO_SUSPEND_MMP: u64 = 2;
pub(crate) const MMP_STATE_ACTIVE: u64 = 0;
pub(crate) const MMP_STATE_INACTIVE: u64 = 1;
pub(crate) const MMP_STATE_NO_HOSTID: u64 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Compat {
    Ok(Vec<bool>),
    WarnToken(Vec<bool>),
    BadToken,
    BadFile,
    NoFiles,
}

pub(crate) const SYSCONF_COMPAT_D: &str = "/etc/zfs/compatibility.d";
pub(crate) const DATA_COMPAT_D: &str = "/usr/share/zfs/compatibility.d";
const COMPAT_MAXSIZE: u64 = 16384;

pub(crate) fn open_dir(path: &Path) -> Option<OwnedFd> {
    let how = OpenHow::new().flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC);
    openat2(AT_FDCWD, path, how).ok()
}

fn open_file(dir: Option<&OwnedFd>, name: &str) -> Option<File> {
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK | OFlag::O_NOCTTY)
        .resolve(ResolveFlag::RESOLVE_NO_MAGICLINKS);
    let fd = if name.starts_with('/') {
        openat2(AT_FDCWD, name, how)
    } else {
        openat2(dir?.as_fd(), name, how)
    };
    fd.ok().map(File::from)
}

fn read_compat_file(file: File) -> Option<Vec<u8>> {
    let size = file.metadata().ok()?.len();
    if !(1..=COMPAT_MAXSIZE).contains(&size) {
        return None;
    }
    let mut text = Vec::with_capacity(size as usize);
    file.take(size).read_to_end(&mut text).ok()?;
    if text.len() as u64 != size || text.pop() != Some(b'\n') {
        return None;
    }
    if let Some(nul) = text.iter().position(|&b| b == 0) {
        text.truncate(nul);
    }
    Some(text)
}

/// Reads the feature set that a `compatibility` property allows, as `zpool_load_compat` does
/// (`lib/libzfs/libzfs_pool.c`).
pub(crate) fn load_compat(compat: &str, sysconf: &Path, data: &Path) -> Compat {
    let count = features().len();
    if compat.is_empty() || compat == "off" {
        return Compat::Ok(vec![true; count]);
    }
    if compat == "legacy" {
        return Compat::Ok(vec![false; count]);
    }
    let sysconf = open_dir(sysconf);
    let data = open_dir(data);
    let mut set = vec![true; count];
    let (mut nofiles, mut badfile, mut badtoken, mut warntoken) = (true, false, false, false);
    for name in compat.split(',').filter(|name| !name.is_empty()) {
        let (file, from_sysconf) = match open_file(sysconf.as_ref(), name) {
            Some(file) => (Some(file), true),
            None => (open_file(data.as_ref(), name), false),
        };
        let Some(text) = file.and_then(read_compat_file) else {
            badfile = true;
            continue;
        };
        nofiles = false;
        let mut file_set = vec![false; count];
        for line in text.split(|&b| b == b'\n') {
            let line = line.split(|&b| b == b'#').next().unwrap_or_default();
            for word in line
                .split(|&b| matches!(b, b',' | b' ' | b'\t'))
                .filter(|w| !w.is_empty())
            {
                match features().iter().position(|f| f.name.as_bytes() == word) {
                    Some(i) => file_set[i] = true,
                    None if from_sysconf => badtoken = true,
                    None => warntoken = true,
                }
            }
        }
        for (all, this) in set.iter_mut().zip(file_set) {
            *all &= this;
        }
    }
    if badfile {
        Compat::BadFile
    } else if nofiles {
        Compat::NoFiles
    } else if badtoken {
        Compat::BadToken
    } else if warntoken {
        Compat::WarnToken(set)
    } else {
        Compat::Ok(set)
    }
}

const SPL_PARAMETERS: &str = "/sys/module/spl/parameters";
const HOSTID_FILE: &str = "/etc/hostid";
const HOSTID_MASK: u64 = 0xffff_ffff;

fn hostid_file(path: &str, exact: bool) -> u64 {
    let Some(file) = open_file(None, path) else {
        return 0;
    };
    if exact || file.metadata().is_ok_and(|m| m.len() >= 4) {
        let mut word = [0u8; 4];
        let mut got = 0;
        let mut file = file;
        while got < word.len() {
            match file.read(&mut word[got..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => got += n,
            }
        }
        if !exact || got == word.len() {
            return u64::from(u32::from_ne_bytes(word));
        }
    }
    0
}

/// The host id that the kernel stamps on the pools it imports (`get_system_hostid`, `lib/libspl/os/linux/gethostid.c`).
/// In place of `/proc/sys/kernel/spl/hostid` it follows `zone_get_hostid` (`module/os/linux/spl/spl-generic.c`).
pub(crate) fn system_hostid() -> u64 {
    let mut hostid = match std::env::var_os("ZFS_HOSTID") {
        Some(text) => strtoull(&text.to_string_lossy(), 0).value,
        None => kernel_hostid(),
    };
    if hostid == 0 {
        hostid = hostid_file(HOSTID_FILE, true);
    }
    hostid & HOSTID_MASK
}

fn kernel_hostid() -> u64 {
    let Some(params) = open_dir(Path::new(SPL_PARAMETERS)) else {
        return 0;
    };
    let line = |name| {
        let mut text = String::new();
        open_file(Some(&params), name)?.read_to_string(&mut text).ok()?;
        (text.pop() == Some('\n') && !text.contains('\n')).then_some(text)
    };
    if let Some(text) = line("spl_hostid") {
        let hostid = text.parse::<u64>().unwrap_or(0) & HOSTID_MASK;
        if hostid != 0 {
            return hostid;
        }
    }
    let path = line("spl_hostid_path").unwrap_or_else(|| HOSTID_FILE.to_owned());
    hostid_file(&path, false) & HOSTID_MASK
}

pub(crate) struct StatusInput<'a> {
    pub(crate) importable: bool,
    pub(crate) hostid: u64,
    pub(crate) compatibility: &'a str,
    pub(crate) compat: Compat,
    pub(crate) ashift: u64,
    pub(crate) supported: Option<&'a [String]>,
    pub(crate) ignore_non_native_ashift: bool,
}

type Check<'a> = &'a dyn Fn(&VdevStats) -> bool;

fn find_problem(vdev: &Vdev, ignore_replacing: bool, check: Check<'_>) -> bool {
    if ignore_replacing && vdev.vdev_type == "replacing" {
        return false;
    }
    if vdev.children.is_empty() {
        vdev.stats.as_ref().is_some_and(check)
    } else {
        vdev.children
            .iter()
            .any(|child| find_problem(child, ignore_replacing, check))
    }
}

fn find_problem_in(config: &PoolConfig, ignore_replacing: bool, check: Check<'_>) -> bool {
    find_problem(&config.vdev_tree, ignore_replacing, check)
        || config
            .l2cache
            .iter()
            .any(|vdev| find_problem(vdev, ignore_replacing, check))
}

fn faulted(vs: &VdevStats) -> bool {
    vs.state == VdevState::Faulted
}

fn missing(vs: &VdevStats) -> bool {
    vs.state == VdevState::CantOpen && vs.aux == VdevAux::OpenFailed
}

fn broken(vs: &VdevStats) -> bool {
    vs.state == VdevState::CantOpen
}

fn errors(vs: &VdevStats) -> bool {
    vs.state == VdevState::Degraded || vs.read_errors != 0 || vs.write_errors != 0 || vs.checksum_errors != 0
}

fn load_info_has(config: &PoolConfig, key: &str) -> Option<u64> {
    config.load_info.as_ref()?.get(key).map(|value| match value {
        NvValue::Uint64(n) => *n,
        _ => 0,
    })
}

fn enabled_when_loaded(config: &PoolConfig, feature: &str) -> bool {
    config
        .load_info
        .as_ref()
        .is_some_and(|info| match info.get("enabled_feat") {
            Some(NvValue::Nvlist(enabled)) => enabled.contains(feature),
            _ => info.contains(feature),
        })
}

/// The statuses that `check_status` tests for before it looks at the pool's features, through the suspended ones,
/// which are all that the health of a pool depends on.
pub(crate) fn early_status(config: &PoolConfig, hostid: u64) -> Result<Option<PoolStatus>, Error> {
    let root = config.root_stats()?;
    let scan = config.scan.as_ref();
    if scan.is_some_and(|ps| ps.func == ScanFunc::Resilver && ps.state == ScanState::Scanning) {
        return Ok(Some(PoolStatus::Resilvering));
    }
    let mut rebuild_end_time = 0;
    for child in &config.vdev_tree.children {
        if let Some(vrs) = &child.rebuild {
            if vrs.state == RebuildState::Active {
                return Ok(Some(PoolStatus::Rebuilding));
            }
            if vrs.state == RebuildState::Complete && vrs.end_time > rebuild_end_time {
                rebuild_end_time = vrs.end_time;
            }
        }
    }
    if rebuild_end_time > 0 {
        let scrub_older = scan.is_none_or(|ps| {
            (ps.state == ScanState::Finished && ps.func == ScanFunc::Scrub && rebuild_end_time > ps.end_time)
                || ps.state == ScanState::None
        });
        if scrub_older {
            return Ok(Some(PoolStatus::RebuildScrub));
        }
    }
    let cant_open = root.state == VdevState::CantOpen;
    if cant_open && root.aux == VdevAux::Active {
        return Ok(Some(match load_info_has(config, "mmp_state") {
            Some(MMP_STATE_ACTIVE) => PoolStatus::HostidActive,
            Some(MMP_STATE_NO_HOSTID) => PoolStatus::HostidRequired,
            _ => PoolStatus::HostidMismatch,
        }));
    }
    let pool_hostid = config.hostid.unwrap_or(0);
    if pool_hostid != 0 && pool_hostid != hostid && config.state == PoolState::Active {
        return Ok(Some(PoolStatus::HostidMismatch));
    }
    if cant_open && root.aux == VdevAux::VersionNewer {
        return Ok(Some(PoolStatus::VersionNewer));
    }
    if cant_open && root.aux == VdevAux::UnsupFeat {
        return Ok(Some(match load_info_has(config, "can_rdonly") {
            Some(_) => PoolStatus::UnsupFeatWrite,
            None => PoolStatus::UnsupFeatRead,
        }));
    }
    if cant_open && root.aux == VdevAux::BadGuidSum {
        return Ok(Some(PoolStatus::BadGuidSum));
    }
    if let Some(suspended) = config.suspended {
        if config.suspended_reason == Some(ZIO_SUSPEND_MMP) {
            return Ok(Some(PoolStatus::IoFailureMmp));
        }
        return Ok(Some(if suspended == ZIO_FAILURE_MODE_CONTINUE {
            PoolStatus::IoFailureContinue
        } else {
            PoolStatus::IoFailureWait
        }));
    }
    Ok(None)
}

/// The status of a pool that is not imported, as `zpool_import_status` decides it (`lib/libzfs/libzfs_status.c`).
pub(crate) fn check_import_status(
    config: &PoolConfig,
    hostid: u64,
    supported: Option<&[String]>,
) -> Result<PoolStatus, Error> {
    let input = StatusInput {
        importable: true,
        hostid,
        compatibility: "",
        compat: Compat::Ok(vec![true; features().len()]),
        ashift: 0,
        supported,
        ignore_non_native_ashift: true,
    };
    check_status(config, &input)
}

/// The status of a pool, as `check_status` decides it (`lib/libzfs/libzfs_status.c`).
pub(crate) fn check_status(config: &PoolConfig, input: &StatusInput<'_>) -> Result<PoolStatus, Error> {
    if let Some(status) = early_status(config, input.hostid)? {
        return Ok(status);
    }
    let root = config.root_stats()?;
    let cant_open = root.state == VdevState::CantOpen;
    if cant_open && root.aux == VdevAux::BadLog {
        return Ok(PoolStatus::BadLog);
    }
    if cant_open {
        if find_problem_in(config, true, &faulted) {
            return Ok(PoolStatus::FaultedDevNr);
        }
        if find_problem_in(config, true, &missing) {
            return Ok(PoolStatus::MissingDevNr);
        }
        if find_problem_in(config, true, &broken) {
            return Ok(PoolStatus::CorruptLabelNr);
        }
        if root.aux == VdevAux::CorruptData {
            return Ok(PoolStatus::CorruptPool);
        }
    }
    if !input.importable && config.error_count.is_some_and(|n| n != 0) {
        return Ok(PoolStatus::CorruptData);
    }
    let checks: [(PoolStatus, Check<'_>); 6] = [
        (PoolStatus::FaultedDevR, &faulted),
        (PoolStatus::MissingDevR, &missing),
        (PoolStatus::CorruptLabelR, &broken),
        (PoolStatus::FailingDev, &errors),
        (PoolStatus::OfflineDev, &|vs| vs.state == VdevState::Offline),
        (PoolStatus::RemovedDev, &|vs| vs.state == VdevState::Removed),
    ];
    for (status, check) in checks {
        if input.importable && status == PoolStatus::FailingDev {
            continue;
        }
        if find_problem_in(config, true, check) {
            return Ok(status);
        }
    }
    let ashift = input.ashift;
    let non_native =
        |vs: &VdevStats| (ashift == 0 || vs.configured_ashift < ashift) && vs.configured_ashift < vs.physical_ashift;
    if !input.ignore_non_native_ashift && find_problem_in(config, false, &non_native) {
        return Ok(PoolStatus::NonNativeAshift);
    }
    if config.errata != 0 {
        return Ok(PoolStatus::Errata);
    }
    let version = config.version;
    let supported_version =
        (SPA_VERSION_INITIAL..=SPA_VERSION_BEFORE_FEATURES).contains(&version) || version == SPA_VERSION_FEATURES;
    if supported_version && version != SPA_VERSION_FEATURES {
        return Ok(if input.compatibility == "legacy" {
            PoolStatus::Ok
        } else {
            PoolStatus::VersionOlder
        });
    }
    if version >= SPA_VERSION_FEATURES {
        let set = match &input.compat {
            Compat::Ok(set) | Compat::WarnToken(set) => set,
            _ => return Ok(PoolStatus::CompatibilityErr),
        };
        for (feature, &allowed) in features().iter().zip(set) {
            let supported = input.supported.is_none_or(|guids| supported(guids, feature.guid));
            if !supported || feature.flags.contains(FeatureFlags::NO_UPGRADE) {
                continue;
            }
            let enabled = if input.importable {
                enabled_when_loaded(config, feature.guid)
            } else {
                config.feature_stats.contains_key(feature.guid)
            };
            if allowed && !enabled {
                return Ok(PoolStatus::FeatDisabled);
            }
            if !allowed && enabled {
                return Ok(PoolStatus::IncompatibleFeat);
            }
        }
    }
    Ok(PoolStatus::Ok)
}

#[cfg(test)]
mod tests;
