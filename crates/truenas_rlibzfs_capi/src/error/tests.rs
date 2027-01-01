// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use truenas_rlibzfs::truenas_nvpair::{EncodeError, NvList};
use truenas_rlibzfs::truenas_zfs_ioctl::{Error as Ioctl, Ioc};
use truenas_rlibzfs::{ModuleVersion, NameError, StreamError, TokenError, VdevClass, VdevRefusal, ZfsType};

use super::*;
use crate::block::Owned;
use crate::testing::{self, slice, texts};

fn text<'a>(text: *const c_char) -> &'a str {
    testing::text(text).unwrap()
}

fn name() -> String {
    "tank/a".to_owned()
}

fn path() -> PathBuf {
    PathBuf::from("/dev/zfs")
}

fn denied() -> io::Error {
    io::Error::from_raw_os_error(Errno::EACCES.0)
}

fn ioctl_errors() -> Vec<Ioctl> {
    let version = ModuleVersion {
        major: 9,
        minor: 9,
        patch: 9,
        release: "1".into(),
    };
    let (path, ioc, errno) = (path, Ioc::PoolStats, Errno::EPERM);
    vec![
        Ioctl::NoModule {
            path: path(),
            source: denied(),
        },
        Ioctl::BadVersion("x".into()),
        Ioctl::UnsupportedModule(version),
        Ioctl::UnsupportedKernel("6.1".into()),
        Ioctl::Open {
            path: path(),
            source: denied(),
        },
        Ioctl::Sysfs {
            path: path(),
            source: denied(),
        },
        Ioctl::BadName(name()),
        Ioctl::Encode {
            ioc,
            source: EncodeError::TooDeep,
        },
        Ioctl::BadReply { ioc, what: "nothing" },
        Ioctl::Unsupported(ioc),
        Ioctl::BadArgs { ioc, errno },
        Ioctl::Failed { ioc, errno },
        Ioctl::SecretMemory(errno),
        Ioctl::ItemsFailed {
            ioc,
            errno,
            failed: vec![("a".into(), Errno::EBUSY)],
            more: 1,
        },
        Ioctl::PromoteConflict { snapshot: name() },
        Ioctl::ProgramFailed {
            errno,
            output: NvList::new(),
        },
    ]
}

fn property_refusals() -> [PropertyRefusal; 17] {
    [
        PropertyRefusal::Unknown,
        PropertyRefusal::Readonly,
        PropertyRefusal::CreationOnly,
        PropertyRefusal::NotInherited,
        PropertyRefusal::ImportOnly,
        PropertyRefusal::NotFor(ZfsType::Snapshot),
        PropertyRefusal::NeedsNumber,
        PropertyRefusal::NeedsText,
        PropertyRefusal::NoSuchValue,
        PropertyRefusal::TooLong,
        PropertyRefusal::BadValue("must be even"),
        PropertyRefusal::BlockTooLarge { largest: 1 },
        PropertyRefusal::GivenByArgs,
        PropertyRefusal::FromStream,
        PropertyRefusal::NotForRaw,
        PropertyRefusal::NotForIncremental,
        PropertyRefusal::TooLongToInherit,
    ]
}

fn key_refusals() -> [KeyRefusal; 13] {
    [
        KeyRefusal::NotEncrypted,
        KeyRefusal::NotEncryptionRoot(name()),
        KeyRefusal::NoKeyGiven,
        KeyRefusal::KeyLoaded,
        KeyRefusal::UnsupportedLocation(name()),
        KeyRefusal::RawKeyLength,
        KeyRefusal::BadHexKey,
        KeyRefusal::PassphraseLength,
        KeyRefusal::NulInPassphrase,
        KeyRefusal::TooFewIterations,
        KeyRefusal::TooManyIterations,
        KeyRefusal::UnusableIterations(0),
        KeyRefusal::RootDataset,
    ]
}

fn resource_refusals() -> [ResourceRefusal; 22] {
    [
        ResourceRefusal::Exists,
        ResourceRefusal::IsPool,
        ResourceRefusal::NoParent(name()),
        ResourceRefusal::ParentNotFilesystem(name()),
        ResourceRefusal::BadName(NameError::TooLong),
        ResourceRefusal::OtherPool(name()),
        ResourceRefusal::SameResource(name()),
        ResourceRefusal::OtherResource(name()),
        ResourceRefusal::TagTooLong,
        ResourceRefusal::NoSuchHold(name()),
        ResourceRefusal::CanmountOff,
        ResourceRefusal::Redacted,
        ResourceRefusal::NoMountpoint(name()),
        ResourceRefusal::BadMountPoint(name()),
        ResourceRefusal::KeyNotLoaded,
        ResourceRefusal::NotEmpty(name()),
        ResourceRefusal::NotMountedAt(name()),
        ResourceRefusal::HasDependents(vec![name()]),
        ResourceRefusal::HasClones(vec![name()]),
        ResourceRefusal::Mounted(vec![path()]),
        ResourceRefusal::SameName,
        ResourceRefusal::BeneathItself(name()),
    ]
}

fn pool_refusals() -> [PoolRefusal; 17] {
    [
        PoolRefusal::BadName(NameError::TooLong),
        PoolRefusal::NoStorage,
        PoolRefusal::NothingToAdd,
        PoolRefusal::PruneAmount,
        PoolRefusal::LegacyCompatibility,
        PoolRefusal::NoTrimSupport,
        PoolRefusal::NotTrimming,
        PoolRefusal::Scrubbing,
        PoolRefusal::ScrubPaused,
        PoolRefusal::ErrorScrubbing,
        PoolRefusal::ErrorScrubPaused,
        PoolRefusal::Resilvering,
        PoolRefusal::Rebuilding,
        PoolRefusal::NotScrubbing,
        PoolRefusal::NeedsFeature("resilver_defer"),
        PoolRefusal::Mounted(vec![path()]),
        PoolRefusal::Vdev {
            class: VdevClass::Log,
            index: 1,
            reason: VdevRefusal::NotLikePool,
        },
    ]
}

fn device_refusals() -> [DeviceRefusal; 8] {
    [
        DeviceRefusal::NotFound,
        DeviceRefusal::HotSpare,
        DeviceRefusal::CacheDevice,
        DeviceRefusal::CacheExpand,
        DeviceRefusal::TooWide { most: 4 },
        DeviceRefusal::NotReplaceableByItself,
        DeviceRefusal::PoolVersion { least: 26 },
        DeviceRefusal::NulInPath,
    ]
}

fn import_errors() -> [ImportError; 14] {
    let (hostid, hostname) = (7, Some("other".to_owned()));
    [
        ImportError::UnsupportedVersion(9999),
        ImportError::UnsupportedFeatures {
            features: BTreeMap::from([("org.example:new".into(), "Does more.".into())]),
            readonly: true,
        },
        ImportError::OtherHost {
            hostid,
            hostname: hostname.clone(),
            timestamp: None,
        },
        ImportError::ActiveOnHost { hostid, hostname },
        ImportError::NoHostid,
        ImportError::ClaimDeviceMissing,
        ImportError::ClaimWriteFailed,
        ImportError::MissingLog(vec![Vdev::default()]),
        ImportError::Exists,
        ImportError::ReadOnlyDevice,
        ImportError::DeviceInUse,
        ImportError::NameTooLong,
        ImportError::BadConfig,
        ImportError::Failed {
            errno: Errno::EIO,
            load_info: None,
        },
    ]
}

fn replication_errors() -> [ReplicationError; 53] {
    use ReplicationError as R;
    let incomplete = |checksum| R::Incomplete {
        snapshot: name(),
        checksum,
        resume_token: None,
    };
    [
        R::Io(io::Error::from_raw_os_error(Errno::EPIPE.0)),
        R::BadStream(StreamError::BadMagic),
        R::NotEarlier(name()),
        R::NoIncrementalSource(name()),
        R::MissingSnapshot(name()),
        R::NeedsRaw(name()),
        R::KeyNotLoaded(name()),
        R::NeedsLargeBlocks,
        R::HeaderTooLarge(9),
        R::Interrupted,
        R::Cancelled,
        R::IntermediatesNeedFrom,
        R::DependencyCycle(vec![name()]),
        R::BookmarkWithMany(name()),
        R::NotSameFilesystem(name()),
        R::SnapshotForMany,
        R::OriginForCompound,
        R::NoOrigin(name()),
        R::NoCloneOrigin(name()),
        R::NeedsForce(name()),
        R::HasSnapshots(name()),
        R::VolumeOverRoot(name()),
        R::VolumeOverChildren(name()),
        R::ResumeExists(name()),
        R::IsClone(name()),
        R::RawOverUnencrypted(name()),
        R::ForceOverEncrypted(name()),
        R::NoDestination(name()),
        R::NoParent(name()),
        R::ParentNotFilesystem(name()),
        R::SourceMismatch(name()),
        R::Modified(name()),
        R::Exists(name()),
        R::NewKeyFailed(name()),
        R::KeyMismatch(name()),
        R::EmbeddedIntoEncrypted(name()),
        incomplete(true),
        incomplete(false),
        R::LargeBlockMismatch,
        R::PoolNeedsUpgrade,
        R::CryptoNotSupported,
        R::QuotaExceeded(name()),
        R::IvsetGuidMissing,
        R::IvsetGuidMismatch,
        R::SpillBlockFlagMissing,
        R::PartiallyComplete(name()),
        R::Untidy(vec![name()]),
        R::NoResumableState(name()),
        R::BadResumeToken(TokenError::Format),
        R::RedactedResume,
        R::ResumeSnapshotGone(name()),
        R::ResumeSnapshotChanged(name()),
        R::ResumeSourceGone(5),
    ]
}

fn failed_logging() -> Error {
    Error::HistoryNotLogged {
        message: "zfs create tank/a".into(),
        source: Ioctl::Failed {
            ioc: Ioc::LogHistory,
            errno: Errno::EPERM,
        },
    }
}

fn replication_error(reason: ReplicationError) -> Error {
    Error::Replication {
        resource: "tank/b".into(),
        reason,
    }
}

fn import_error(reason: ImportError) -> Error {
    Error::Import { pool: name(), reason }
}

fn key_refused(reason: KeyRefusal) -> Error {
    Error::KeyRefused {
        resource: "tank/b".into(),
        reason,
    }
}

fn errors() -> Vec<Error> {
    let mut errors: Vec<_> = ioctl_errors().into_iter().map(Error::Ioctl).collect();
    errors.extend([
        Error::NoSuchPool(name()),
        Error::Mounts(denied()),
        Error::BeingReceived(name()),
        Error::MountFlags {
            mount_point: path(),
            source: denied(),
        },
        Error::Mount {
            resource: name(),
            mount_point: path(),
            source: denied(),
        },
        Error::Unmount {
            resource: name(),
            mount_point: path(),
            source: denied(),
        },
        Error::NotMounted {
            resource: name(),
            source: Box::new(key_refused(KeyRefusal::NoKeyGiven)),
        },
        Error::NotDestroyed {
            resource: name(),
            failures: Vec::new(),
        },
        Error::PoolSearch {
            path: path(),
            source: denied(),
        },
        Error::Label(denied()),
        Error::KeyFile {
            path: path(),
            source: denied(),
        },
        Error::Crypto("no random bytes".into()),
        failed_logging(),
    ]);
    errors.extend(property_refusals().map(|reason| Error::PropertyRefused {
        property: "compression".into(),
        reason,
    }));
    errors.extend(key_refusals().map(key_refused));
    errors.extend(resource_refusals().map(|reason| Error::ResourceRefused {
        resource: "tank/b".into(),
        reason,
    }));
    errors.extend(pool_refusals().map(|reason| Error::PoolRefused { pool: name(), reason }));
    errors.extend(device_refusals().map(|reason| Error::DeviceRefused {
        pool: name(),
        device: "sda".into(),
        reason,
    }));
    errors.extend(import_errors().map(import_error));
    errors.extend(replication_errors().map(replication_error));
    errors
}

fn described(fail: impl Into<Fail>) -> Owned<rlibzfs_error> {
    Owned::new(|arena| describe(&fail.into(), arena))
}

fn read<T>(owned: &Owned<T>) -> &T {
    unsafe { &*owned.as_ptr() }
}

fn header_codes() -> BTreeSet<u32> {
    let header = include_str!("../../include/truenas_rlibzfs/error.h");
    let body = header
        .split("enum rlibzfs_code {")
        .nth(1)
        .unwrap()
        .split('}')
        .next()
        .unwrap();
    let codes = body.lines().filter_map(|line| line.split_once(" = "));
    codes
        .map(|(_, code)| code.trim_end_matches(',').parse().unwrap())
        .collect()
}

#[test]
fn each_reason_has_a_code_that_no_other_reason_has() {
    let mut codes = BTreeSet::from([
        rlibzfs_code::RLIBZFS_E_NONE as u32,
        rlibzfs_code::RLIBZFS_E_CALL_ARGUMENT as u32,
        rlibzfs_code::RLIBZFS_E_CALL_BUG as u32,
        rlibzfs_code::RLIBZFS_E_CALL_SYSTEM as u32,
    ]);
    for error in errors() {
        let shown = format!("{error:?}");
        assert!(codes.insert(read(&described(error)).code as u32), "{shown}");
    }
    assert_eq!(codes, header_codes());
}

#[test]
fn a_code_starts_with_the_name_and_number_of_its_area() {
    let others = [
        Fail::argument("is missing"),
        Fail::System(denied()),
        Fail::Bug("it panicked".into()),
    ];
    for fail in errors().into_iter().map(Fail::from).chain(others) {
        let error = described(fail);
        let (area, code) = (read(&error).area, read(&error).code);
        let prefix = format!("{area:?}_").replace("RLIBZFS_AREA_", "RLIBZFS_E_");
        assert!(format!("{code:?}").starts_with(&prefix), "{code:?} is in {area:?}");
        assert_eq!(code as u32 / 100, area as u32, "{code:?} is in {area:?}");
    }
}

#[test]
fn an_error_without_an_errno_takes_that_of_its_cause_or_of_its_kind() {
    let ioc = Ioc::PoolStats;
    let cases = [
        (Error::Mounts(denied()), Errno::EACCES.0),
        (failed_logging(), Errno::EPERM.0),
        (Error::SecretMemory(Errno::ENOMEM), Errno::ENOMEM.0),
        (Error::Ioctl(Ioctl::SecretMemory(Errno::ENOMEM)), Errno::ENOMEM.0),
        (key_refused(KeyRefusal::NoKeyGiven), Errno::EINVAL.0),
        (
            Error::NotMounted {
                resource: name(),
                source: Box::new(key_refused(KeyRefusal::NoKeyGiven)),
            },
            Errno::EINVAL.0,
        ),
        (Error::Ioctl(Ioctl::UnsupportedKernel("6.1".into())), Errno::ENOTSUP.0),
        (Error::BadReply { ioc, what: "nothing" }, 71),
        (Error::Ioctl(Ioctl::BadReply { ioc, what: "nothing" }), 71),
        (Error::Crypto("no random bytes".into()), Errno::EIO.0),
    ];
    for (error, errno) in cases {
        let shown = format!("{error:?}");
        assert_eq!(read(&described(error)).errnum, errno, "{shown}");
    }
}

#[test]
fn the_text_names_each_cause_once() {
    let logging = described(failed_logging());
    let stream = described(replication_error(ReplicationError::Io(io::Error::from_raw_os_error(
        Errno::EPIPE.0,
    ))));
    assert_eq!(
        text(read(&logging).text),
        "the call succeeded, but \"zfs create tank/a\" could not be logged to the pool's history: \
         ZFS_IOC_LOG_HISTORY failed: Operation not permitted (os error 1)"
    );
    assert_eq!(
        text(read(&stream).text),
        "cannot replicate \"tank/b\": the stream failed: Broken pipe (os error 32)"
    );
}

#[test]
fn only_an_error_after_the_change_says_that_it_was_applied() {
    let applied: BTreeSet<_> = errors()
        .into_iter()
        .map(described)
        .filter(|error| read(error).change_applied)
        .map(|error| read(&error).code)
        .collect();
    let after = [
        rlibzfs_code::RLIBZFS_E_POOL_HISTORY_NOT_LOGGED,
        rlibzfs_code::RLIBZFS_E_MOUNT_NOT_MOUNTED,
        rlibzfs_code::RLIBZFS_E_MOUNT_FLAGS,
        rlibzfs_code::RLIBZFS_E_REPLICATION_UNTIDY,
    ];
    assert_eq!(applied, after.into());
}

fn failures(error: &Owned<rlibzfs_error>) -> &[rlibzfs_failure] {
    let error = read(error);
    slice(error.failures, error.num_failures)
}

#[test]
fn a_destroy_lists_what_it_left_and_which_of_it_is_the_cause() {
    let left = |name: &str, kind, errno, holds: &[&str], clones: &[&str]| DestroyFailure {
        name: name.into(),
        kind,
        errno,
        holds: holds.iter().map(|&tag| tag.to_owned()).collect(),
        clones: clones.iter().map(|&clone| clone.to_owned()).collect(),
    };
    let error = described(Error::NotDestroyed {
        resource: "tank/a".into(),
        failures: vec![
            left("tank/a@1", ZfsType::Snapshot, Errno::EBUSY, &["keep", "send"], &[]),
            left("tank/a@2", ZfsType::Snapshot, Errno::EEXIST, &[], &["tank/c"]),
            left("tank/a", ZfsType::Filesystem, Errno::EBUSY, &[], &[]),
        ],
    });
    let shown: Vec<_> = failures(&error)
        .iter()
        .map(|failure| {
            (
                text(failure.name),
                failure.errnum,
                unsafe { failure.kind.assume_init() },
                failure.root_cause,
                texts(failure.holds, failure.num_holds),
                texts(failure.clones, failure.num_clones),
            )
        })
        .collect();
    use rlibzfs_type::{RLIBZFS_TYPE_FILESYSTEM, RLIBZFS_TYPE_SNAPSHOT};
    assert_eq!(
        shown,
        [
            (
                "tank/a@1",
                16,
                RLIBZFS_TYPE_SNAPSHOT,
                true,
                vec!["keep", "send"],
                vec![]
            ),
            ("tank/a@2", 17, RLIBZFS_TYPE_SNAPSHOT, false, vec![], vec!["tank/c"]),
            ("tank/a", 16, RLIBZFS_TYPE_FILESYSTEM, false, vec![], vec![]),
        ]
    );
}

#[test]
fn a_missing_log_mirror_is_named_by_its_devices() {
    let disk = |path: &str| Vdev {
        vdev_type: "disk".into(),
        path: Some(path.into()),
        ..Vdev::default()
    };
    let mirror = Vdev {
        vdev_type: "mirror".into(),
        children: vec![disk("/dev/sda"), disk("/dev/sdb")],
        ..Vdev::default()
    };
    let error = described(import_error(ImportError::MissingLog(vec![mirror])));
    let names: Vec<_> = failures(&error).iter().map(|failure| text(failure.name)).collect();
    assert_eq!(names, ["sda", "sdb"]);
}

#[test]
fn a_scan_that_needs_a_feature_names_it() {
    let error = described(Error::PoolRefused {
        pool: "tank".into(),
        reason: PoolRefusal::NeedsFeature("resilver_defer"),
    });
    let names: Vec<_> = failures(&error).iter().map(|failure| text(failure.name)).collect();
    assert_eq!((text(read(&error).subject), names), ("tank", vec!["resilver_defer"]));
}

#[test]
fn what_is_mounted_in_the_way_of_a_call_is_named_by_its_mount_points() {
    let points = || ["/mnt/b", "/mnt/a"].map(PathBuf::from).to_vec();
    let refused = [
        Error::ResourceRefused {
            resource: "tank".into(),
            reason: ResourceRefusal::Mounted(points()),
        },
        Error::PoolRefused {
            pool: "tank".into(),
            reason: PoolRefusal::Mounted(points()),
        },
    ];
    for error in refused.map(described) {
        let names: Vec<_> = failures(&error).iter().map(|failure| text(failure.name)).collect();
        assert_eq!((read(&error).errnum, names), (Errno::EBUSY.0, vec!["/mnt/b", "/mnt/a"]));
    }
}

#[test]
fn a_feature_that_the_module_lacks_comes_with_what_it_does() {
    let [_, unsupported, ..] = import_errors();
    let error = described(import_error(unsupported));
    let [feature] = failures(&error) else { panic!() };
    assert_eq!(
        (text(feature.name), text(feature.description)),
        ("org.example:new", "Does more.")
    );
}
