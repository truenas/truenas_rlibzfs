// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};

use super::config::{PoolConfig, PoolState, VdevAux, VdevState};
use super::status::{DATA_COMPAT_D, PoolStatus, SYSCONF_COMPAT_D};
use super::{LoadInfo, Pool};

const MSG_URL: &str = "https://openzfs.github.io/openzfs-docs/msg/";

const ERRATA_ZOL_2094_SCRUB: u64 = 1;
const ERRATA_ZOL_2094_ASYNC_DESTROY: u64 = 2;
const ERRATA_ZOL_6845_ENCRYPTION: u64 = 3;
const ERRATA_ZOL_8308_ENCRYPTION: u64 = 4;

const RECOVER: [&str; 10] = [
    "Recovery is possible, but will result in some data loss.",
    "Returning the pool to its state as of {} should correct the problem.",
    "Reverting the pool to an earlier state should correct the problem.",
    "Approximately {} minutes of data must be discarded, irreversibly.",
    "Approximately {} seconds of data must be discarded, irreversibly.",
    "After rewind, at least one persistent user-data error will remain.",
    "After rewind, several persistent user-data errors will remain.",
    "Recovery can be attempted by executing 'zpool {} -F {}'.",
    "A scrub of the pool is strongly recommended after recovery.",
    "Destroy and re-create the pool from a backup source.",
];

/// What `zpool status`, or for a pool that is not imported `zpool import`, says about a pool's status: why it calls the
/// pool out, what to do about it, and where to read more.
///
/// Each text is the paragraph that `print_status_reason` or `show_import` prints (`cmd/zpool/zpool_main.c`), with its
/// line breaks and indents as single spaces and three typos of `print_status_reason` fixed.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusExplanation {
    /// Why, as the `status:` paragraph says it.
    pub reason: String,
    /// What to do, as the `action:` paragraph says it.
    pub action: Option<String>,
    /// The page of the OpenZFS documentation on the status, which the `see:` line names.
    pub url: Option<String>,
}

impl Pool {
    /// What `zpool status` says about [`Pool::status`]. A recovery that the pool's last load found possible is
    /// dated in UTC, where the tools use local time.
    ///
    /// `None` when [`PoolMask::STATUS`](super::PoolMask::STATUS) was not asked for, when the status is
    /// [`PoolStatus::Ok`], and for [`PoolStatus::CorruptCache`], [`PoolStatus::BadGuidSum`],
    /// [`PoolStatus::HostidActive`] and [`PoolStatus::HostidRequired`], which only an import reports and which
    /// `zpool status` does not explain.
    pub fn status_explanation(&self) -> Option<StatusExplanation> {
        let config = self.config.as_ref()?;
        explain(&self.name, self.status?, config.errata, config.load_info.as_ref())
    }
}

pub(crate) fn explain(
    pool: &str,
    status: PoolStatus,
    errata: u64,
    load_info: Option<&NvList>,
) -> Option<StatusExplanation> {
    use PoolStatus as S;

    let degraded = "Sufficient replicas exist for the pool to continue functioning in a degraded state.";
    let stopped = "There are insufficient replicas for the pool to continue functioning.";
    let unsupported = "not supported on this system:";
    let online = "Online the device using 'zpool online' or replace the device with 'zpool replace'.";
    let (reason, action): (String, Option<String>) = match status {
        S::MissingDevR | S::MissingDevNr => (
            format!(
                "One or more devices could not be opened. {}",
                if status == S::MissingDevR { degraded } else { stopped }
            ),
            Some("Attach the missing device and online it using 'zpool online'.".into()),
        ),
        S::CorruptLabelR => (
            format!("One or more devices could not be used because the label is missing or invalid. {degraded}"),
            Some("Replace the device using 'zpool replace'.".into()),
        ),
        S::CorruptLabelNr => (
            format!("One or more devices could not be used because the label is missing or invalid. {stopped}"),
            Some(recover(pool, load_info)),
        ),
        S::FailingDev => (
            "One or more devices has experienced an unrecoverable error. An attempt was made to correct the \
             error. Applications are unaffected."
                .into(),
            Some(
                "Determine if the device needs to be replaced, and clear the errors using 'zpool clear' or \
                 replace the device with 'zpool replace'."
                    .into(),
            ),
        ),
        S::OfflineDev => (
            format!("One or more devices has been taken offline by the administrator. {degraded}"),
            Some(online.into()),
        ),
        S::RemovedDev => (
            format!("One or more devices have been removed. {degraded}"),
            Some(online.into()),
        ),
        S::Resilvering | S::Rebuilding => (
            "One or more devices is currently being resilvered. The pool will continue to function, possibly in \
             a degraded state."
                .into(),
            Some("Wait for the resilver to complete.".into()),
        ),
        S::RebuildScrub => (
            "One or more devices have been sequentially resilvered, scrubbing the pool is recommended.".into(),
            Some("Use 'zpool scrub' to verify all data checksums.".into()),
        ),
        S::CorruptData => (
            "One or more devices has experienced an error resulting in data corruption. Applications may be \
             affected."
                .into(),
            Some("Restore the file in question if possible. Otherwise restore the entire pool from backup.".into()),
        ),
        S::CorruptPool => (
            "The pool metadata is corrupted and the pool cannot be opened.".into(),
            Some(recover(pool, load_info)),
        ),
        S::VersionOlder => (
            "The pool is formatted using a legacy on-disk format. The pool can still be used, but some features \
             are unavailable."
                .into(),
            Some(
                "Upgrade the pool using 'zpool upgrade'. Once this is done, the pool will no longer be accessible \
                 on software that does not support feature flags."
                    .into(),
            ),
        ),
        S::VersionNewer => (
            "The pool has been upgraded to a newer, incompatible on-disk version. The pool cannot be accessed on \
             this system."
                .into(),
            Some("Access the pool from a system running more recent software, or restore the pool from backup.".into()),
        ),
        S::FeatDisabled => (
            "Some supported and requested features are not enabled on the pool. The pool can still be used, but \
             some features are unavailable."
                .into(),
            Some(
                "Enable all features using 'zpool upgrade'. Once this is done, the pool may no longer be \
                 accessible by software that does not support the features. See zpool-features(7) for details."
                    .into(),
            ),
        ),
        S::CompatibilityErr => (
            "This pool has a compatibility list specified, but it could not be read/parsed at this time. The pool \
             can still be used, but this should be investigated."
                .into(),
            Some(format!(
                "Check the value of the 'compatibility' property against the appropriate file in \
                 {SYSCONF_COMPAT_D} or {DATA_COMPAT_D}."
            )),
        ),
        S::IncompatibleFeat => (
            "One or more features are enabled on the pool despite not being requested by the 'compatibility' \
             property."
                .into(),
            Some(format!(
                "Consider setting 'compatibility' to an appropriate value, or adding needed features to the \
                 relevant file in {SYSCONF_COMPAT_D} or {DATA_COMPAT_D}."
            )),
        ),
        S::UnsupFeatRead => (
            format!(
                "The pool cannot be accessed on this system because it uses the following feature(s) {unsupported}{}",
                features(load_info)
            ),
            Some(
                "Access the pool from a system that supports the required feature(s), or restore the pool from \
                 backup."
                    .into(),
            ),
        ),
        S::UnsupFeatWrite => (
            format!(
                "The pool can only be accessed in read-only mode on this system. It cannot be accessed in \
                 read-write mode because it uses the following feature(s) {unsupported}{}",
                features(load_info)
            ),
            Some(
                "The pool cannot be accessed in read-write mode. Import the pool with \"-o readonly=on\", access \
                 the pool from a system that supports the required feature(s), or restore the pool from backup."
                    .into(),
            ),
        ),
        S::FaultedDevR => (
            format!("One or more devices are faulted in response to persistent errors. {degraded}"),
            Some("Replace the faulted device, or use 'zpool clear' to mark the device repaired.".into()),
        ),
        S::FaultedDevNr => (
            format!("One or more devices are faulted in response to persistent errors. {stopped}"),
            Some(
                "Destroy and re-create the pool from a backup source. Manually marking the device repaired using \
                 'zpool clear' may allow some data to be recovered."
                    .into(),
            ),
        ),
        S::IoFailureMmp => (
            "The pool is suspended because multihost writes failed or were delayed; another system could import \
             the pool undetected."
                .into(),
            Some(
                "Make sure the pool's devices are connected, then reboot your system and import the pool or run \
                 'zpool clear' to resume the pool."
                    .into(),
            ),
        ),
        S::IoFailureWait | S::IoFailureContinue => (
            "One or more devices are faulted in response to IO failures.".into(),
            Some("Make sure the affected devices are connected, then run 'zpool clear'.".into()),
        ),
        S::BadLog => (
            "An intent log record could not be read. Waiting for administrator intervention to fix the faulted \
             pool."
                .into(),
            Some(
                "Either restore the affected device(s) and run 'zpool online', or ignore the intent log records \
                 by running 'zpool clear'."
                    .into(),
            ),
        ),
        S::NonNativeAshift => (
            "One or more devices are configured to use a non-native block size. Expect reduced performance.".into(),
            Some(
                "Replace affected devices with devices that support the configured block size, or migrate data \
                 to a properly configured pool."
                    .into(),
            ),
        ),
        S::HostidMismatch => (
            "Mismatch between pool hostid and system hostid on imported pool. This pool was previously imported \
             into a system with a different hostid, and then was verbatim imported into this system."
                .into(),
            Some(
                "Export this pool on all systems on which it is imported. Then import it to correct the mismatch."
                    .into(),
            ),
        ),
        S::Errata => erratum(errata),
        S::CorruptCache | S::BadGuidSum | S::HostidActive | S::HostidRequired | S::Ok => return None,
    };
    Some(StatusExplanation {
        reason,
        action,
        url: status.msgid().map(|id| format!("{MSG_URL}{id}")),
    })
}

fn erratum(errata: u64) -> (String, Option<String>) {
    let mut reason = format!("Errata #{errata} detected.");
    let action = match errata {
        ERRATA_ZOL_2094_SCRUB => Some("To correct the issue run 'zpool scrub'."),
        ERRATA_ZOL_6845_ENCRYPTION => {
            reason.push_str(
                " Existing encrypted datasets contain an on-disk incompatibility which needs to be corrected.",
            );
            Some(
                "To correct the issue backup existing encrypted datasets to new encrypted datasets and destroy the \
                 old ones. 'zfs mount -o ro' can be used to temporarily mount existing encrypted datasets readonly.",
            )
        }
        ERRATA_ZOL_8308_ENCRYPTION => {
            reason.push_str(
                " Existing encrypted snapshots and bookmarks contain an on-disk incompatibility. This may cause \
                 on-disk corruption if they are used with 'zfs recv'.",
            );
            Some(
                "To correct the issue, enable the bookmark_v2 feature. No additional action is needed if there are \
                 no encrypted snapshots or bookmarks. If preserving the encrypted snapshots and bookmarks is \
                 required, use a non-raw send to backup and restore them. Alternately, they may be removed to \
                 resolve the incompatibility.",
            )
        }
        _ => None,
    };
    (reason, action.map(str::to_owned))
}

/// What `show_import` says about the status of a pool that is not imported, and nothing for one that such a pool cannot
/// have. It has no reason for two that such a pool can have, which get the one of `print_status_reason`.
pub(crate) fn explain_import(config: &PoolConfig, status: PoolStatus) -> Option<StatusExplanation> {
    use PoolStatus as S;

    let missing = "One or more devices are missing from the system.";
    let unsupported = || features(config.load_info.as_ref());
    let reason = match status {
        S::MissingDevR | S::MissingDevNr => missing.into(),
        S::BadGuidSum => format!(
            "{missing} Additional devices are known to be part of this pool, though their exact configuration cannot \
             be determined."
        ),
        S::CorruptLabelR | S::CorruptLabelNr => "One or more devices contains corrupted data.".into(),
        S::OfflineDev => "One or more devices are offlined.".into(),
        S::CorruptPool => "The pool metadata is corrupted.".into(),
        S::VersionOlder => "The pool is formatted using a legacy on-disk version.".into(),
        S::VersionNewer => "The pool is formatted using an incompatible version.".into(),
        S::FeatDisabled => "Some supported features are not enabled on the pool. (Note that they may be intentionally \
                            disabled if the 'compatibility' property is set.)"
            .into(),
        S::UnsupFeatRead => format!(
            "The pool uses the following feature(s) not supported on this system:{}",
            unsupported()
        ),
        S::UnsupFeatWrite => format!(
            "The pool can only be accessed in read-only mode on this system. It cannot be accessed in read-write mode \
             because it uses the following feature(s) not supported on this system:{}",
            unsupported()
        ),
        S::HostidActive => "The pool is currently imported by another system.".into(),
        S::HostidRequired => "The pool has the multihost property on. It cannot be safely imported when the system \
                              hostid is not set."
            .into(),
        S::HostidMismatch => "The pool was last accessed by another system.".into(),
        S::FaultedDevR | S::FaultedDevNr => "One or more devices are faulted.".into(),
        S::BadLog => "An intent log record cannot be read.".into(),
        S::Resilvering | S::Rebuilding => "One or more devices were being resilvered.".into(),
        S::RemovedDev | S::RebuildScrub => explain(&config.name, status, 0, None)?.reason,
        S::Errata => format!("Errata #{} detected.", config.errata),
        S::CorruptCache
        | S::CorruptData
        | S::FailingDev
        | S::IoFailureWait
        | S::IoFailureContinue
        | S::IoFailureMmp
        | S::NonNativeAshift
        | S::CompatibilityErr
        | S::IncompatibleFeat
        | S::Ok => return None,
    };
    Some(StatusExplanation {
        reason,
        action: import_action(config, status),
        url: status.msgid().map(|id| format!("{MSG_URL}{id}")),
    })
}

fn import_action(config: &PoolConfig, status: PoolStatus) -> Option<String> {
    use PoolStatus as S;

    let root = config.vdev_tree.stats.as_ref()?;
    let mut action = match root.state {
        VdevState::Healthy => match status {
            S::VersionOlder | S::FeatDisabled => {
                "The pool can be imported using its name or numeric identifier, though some features will not be \
                 available without an explicit 'zpool upgrade'."
            }
            S::HostidMismatch => "The pool can be imported using its name or numeric identifier and the '-f' flag.",
            S::Errata => import_erratum(config.errata)?,
            _ => "The pool can be imported using its name or numeric identifier.",
        }
        .to_owned(),
        VdevState::Degraded => "The pool can be imported despite missing or damaged devices. The fault tolerance of \
                                the pool may be compromised if imported."
            .to_owned(),
        _ => match status {
            S::VersionNewer => {
                "The pool cannot be imported. Access the pool on a system running newer software, or recreate the pool \
                 from backup."
            }
            S::UnsupFeatRead => {
                "The pool cannot be imported. Access the pool on a system that supports the required feature(s), or \
                 recreate the pool from backup."
            }
            S::UnsupFeatWrite => {
                "The pool cannot be imported in read-write mode. Import the pool with '-o readonly=on', access the \
                 pool on a system that supports the required feature(s), or recreate the pool from backup."
            }
            S::MissingDevR | S::MissingDevNr | S::BadGuidSum => {
                "The pool cannot be imported. Attach the missing devices and try again."
            }
            S::HostidActive => {
                let info = LoadInfo::of(config);
                return Some(format!(
                    "The pool must be exported from {} (hostid={:x}) before it can be safely imported.",
                    info.text("mmp_hostname").as_deref().unwrap_or("unknown"),
                    info.number("mmp_hostid").unwrap_or(0)
                ));
            }
            S::HostidRequired => "Set a unique system hostid with the zgenhostid(8) command.",
            _ => "The pool cannot be imported due to damaged devices or data.",
        }
        .to_owned(),
    };
    let closed = matches!(root.state, VdevState::Closed | VdevState::CantOpen);
    if closed && root.aux == VdevAux::CorruptData {
        match config.state {
            PoolState::Destroyed => {
                action.push_str(" The pool was destroyed, but can be imported using the '-Df' flags.");
            }
            PoolState::Exported => {}
            _ => action.push_str(" The pool may be active on another system, but can be imported using the '-f' flag."),
        }
    }
    Some(action)
}

fn import_erratum(errata: u64) -> Option<&'static str> {
    Some(match errata {
        ERRATA_ZOL_2094_SCRUB => {
            "The pool can be imported using its name or numeric identifier, however there is a compatibility issue \
             which should be corrected by running 'zpool scrub'"
        }
        ERRATA_ZOL_2094_ASYNC_DESTROY => {
            "The pool cannot be imported with this version of ZFS due to an active asynchronous destroy. Revert to an \
             earlier version and allow the destroy to complete before updating."
        }
        ERRATA_ZOL_6845_ENCRYPTION => {
            "Existing encrypted datasets contain an on-disk incompatibility, which needs to be corrected. Backup these \
             datasets to new encrypted datasets and destroy the old ones."
        }
        ERRATA_ZOL_8308_ENCRYPTION => {
            "Existing encrypted snapshots and bookmarks contain an on-disk incompatibility. This may cause on-disk \
             corruption if they are used with 'zfs recv'. To correct the issue, enable the bookmark_v2 feature. No \
             additional action is needed if there are no encrypted snapshots or bookmarks. If preserving the encrypted \
             snapshots and bookmarks is required, use a non-raw send to backup and restore them. Alternately, they may \
             be removed to resolve the incompatibility."
        }
        _ => return None,
    })
}

/// The features `zpool_collect_unsup_feat` lists (`lib/libzfs/libzfs_pool.c`).
fn features(load_info: Option<&NvList>) -> String {
    let Some(NvValue::Nvlist(unsupported)) = load_info.and_then(|info| info.get("unsup_feat")) else {
        return String::new();
    };
    let named: Vec<String> = unsupported
        .iter()
        .map(|pair| {
            let name = pair.name().to_string_lossy();
            match pair.value() {
                NvValue::String(desc) if !desc.is_empty() => format!("{name} ({})", desc.to_string_lossy()),
                _ => name.into_owned(),
            }
        })
        .collect();
    if named.is_empty() {
        String::new()
    } else {
        format!(" {}", named.join(", "))
    }
}

fn fill(template: &str, values: &[&str]) -> String {
    let mut out = template.to_owned();
    for value in values {
        out = out.replacen("{}", value, 1);
    }
    out
}

/// What `zpool_explain_recover` says (`lib/libzfs/libzfs_pool.c`).
fn recover(pool: &str, load_info: Option<&NvList>) -> String {
    let rewind = match load_info.and_then(|info| info.get("rewind_info")) {
        Some(NvValue::Nvlist(rewind)) => rewind,
        _ => return RECOVER[9].to_owned(),
    };
    let Some(&NvValue::Uint64(to)) = rewind.get("rewind_txg_ts") else {
        return RECOVER[9].to_owned();
    };
    let loss = match rewind.get("seconds_of_rewind") {
        Some(&NvValue::Int64(loss)) => loss,
        _ => -1,
    };
    let errors = match rewind.get("verify_data_errors") {
        Some(&NvValue::Uint64(errors)) => errors,
        _ => u64::MAX,
    };
    let mut out = vec![RECOVER[0].to_owned()];
    out.push(match ctime_utc(to as i64) {
        Some(time) => fill(RECOVER[1], &[&time]),
        None => RECOVER[2].to_owned(),
    });
    if loss > 120 {
        out.push(fill(RECOVER[3], &[&(loss.saturating_add(30) / 60).to_string()]));
    } else if loss > 0 {
        out.push(fill(RECOVER[4], &[&loss.to_string()]));
    }
    match errors {
        0 | u64::MAX => {}
        1 => out.push(RECOVER[5].to_owned()),
        _ => out.push(RECOVER[6].to_owned()),
    }
    out.push(fill(RECOVER[7], &["clear", pool]));
    out.push(RECOVER[8].to_owned());
    out.join(" ")
}

/// The time as `ctime` gives it, but in UTC and with the zone named, or `None` where `localtime_r` fails.
fn ctime_utc(secs: i64) -> Option<String> {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    i32::try_from(year - 1900).ok()?;
    Some(format!(
        "{} {} {day} {:02}:{:02}:{:02} {year} UTC",
        DAYS[days.rem_euclid(7) as usize],
        MONTHS[month as usize - 1],
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    ))
}

#[cfg(test)]
pub(crate) mod tests;
