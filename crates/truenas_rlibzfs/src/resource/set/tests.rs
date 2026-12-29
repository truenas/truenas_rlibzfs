// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::testing::{name, put_nvlist};
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;
use crate::pool::PoolConfig;
use crate::props::{Prop, Source, Value};
use crate::resource::create::tests::{config, raidz};
use crate::resource::{DMU_OST_ZFS, DMU_OST_ZVOL};
use crate::snapshot::model::prop_entry;

pub(crate) const LARGEST: u64 = 1 << 17;

type Log = Arc<Mutex<Vec<(Ioc, bool, NvList)>>>;

pub(crate) fn pool_props() -> NvList {
    let mut largest = NvList::new();
    largest.push("value", LARGEST).unwrap();
    largest.push("source", 1u64).unwrap();
    let mut props = NvList::new();
    props.push("maxblocksize", largest).unwrap();
    props
}

pub(crate) const ENCRYPTED: &str = "tank/secret";

pub(crate) fn resource_props(resource: &str) -> NvList {
    let mut props = NvList::new();
    if resource
        .strip_prefix(ENCRYPTED)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    {
        let mut entry = NvList::new();
        let cipher = ZfsProp::Encryption.desc().index_value("aes-256-gcm").unwrap();
        entry.push("value", cipher).unwrap();
        props.push("encryption", NvValue::Nvlist(entry)).unwrap();
    }
    props
}

fn kernel(kind: ZfsType, refuse: &'static [&'static str]) -> (Zfs, Log) {
    kernel_logging(None, kind, refuse)
}

fn kernel_logging(prefix: Option<&str>, kind: ZfsType, refuse: &'static [&'static str]) -> (Zfs, Log) {
    let log = Log::default();
    let seen = Arc::clone(&log);
    let zfs = Zfs::fake_logging(prefix, move |ioc, cmd, src, dst| {
        let sent = if src.is_empty() {
            NvList::new()
        } else {
            NvList::unpack(src).unwrap()
        };
        seen.lock().unwrap().push((ioc, cmd.zc_simple != 0, sent));
        match ioc {
            Ioc::ObjsetStats => {
                cmd.zc_objset_stats.dds_type = if kind == ZfsType::Volume {
                    DMU_OST_ZVOL
                } else {
                    DMU_OST_ZFS
                };
                cmd.zc_objset_stats.dds_is_snapshot = u8::from(kind == ZfsType::Snapshot);
                if cmd.zc_simple == 0 {
                    put_nvlist(cmd, dst, &resource_props(&name(cmd)))?;
                }
                Ok(())
            }
            Ioc::PoolGetProps => put_nvlist(cmd, dst, &pool_props()),
            Ioc::LogHistory => put_nvlist(cmd, dst, &NvList::new()),
            Ioc::SetProp => {
                let mut errors = NvList::new();
                for &name in refuse {
                    errors.push(name, Errno::EPERM.0).unwrap();
                }
                put_nvlist(cmd, dst, &errors)?;
                if refuse.is_empty() { Ok(()) } else { Err(Errno::EPERM) }
            }
            _ => Ok(()),
        }
    });
    (zfs, log)
}

pub(crate) fn refusal(result: Result<impl std::fmt::Debug, Error>) -> PropertyRefusal {
    match result {
        Err(Error::PropertyRefused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

fn set(property: &str, value: impl Into<NewValue>) -> Result<SetResourcePropertiesArgs<'static>, Error> {
    let mut args = SetResourcePropertiesArgs::new("tank/ds");
    args.set(property, value)?;
    Ok(args)
}

fn sent(args: &SetResourcePropertiesArgs<'_>) -> NvList {
    args.changes.to_nvlist().unwrap()
}

fn list(pairs: &[(&str, NewValue)]) -> NvList {
    let mut changes = Changes::default();
    for (name, value) in pairs {
        changes.put(name, value.clone());
    }
    changes.to_nvlist().unwrap()
}

#[test]
fn read_only_and_creation_only_properties_are_refused_for_set_and_inherit() {
    assert_eq!(refusal(set("used", 1)), PropertyRefusal::Readonly);
    assert_eq!(refusal(set("casesensitivity", "mixed")), PropertyRefusal::CreationOnly);
    assert_eq!(refusal(set("volblocksize", 16384)), PropertyRefusal::CreationOnly);
    let (zfs, log) = kernel(ZfsType::Filesystem, &[]);
    for (property, reason) in [
        ("used", PropertyRefusal::Readonly),
        ("utf8only", PropertyRefusal::CreationOnly),
    ] {
        let args = InheritResourcePropertyArgs {
            resource: "tank/ds",
            property,
            ..Default::default()
        };
        assert_eq!(refusal(zfs.inherit_resource_property(&args)), reason, "{property}");
    }
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn a_value_must_be_of_its_propertys_kind_and_an_index_value_is_sent_as_its_number() {
    assert_eq!(refusal(set("quota", "1G")), PropertyRefusal::NeedsNumber);
    assert_eq!(refusal(set("sharenfs", 1)), PropertyRefusal::NeedsText);
    assert_eq!(refusal(set("compression", "lz5")), PropertyRefusal::NoSuchValue);
    assert_eq!(refusal(set("compression", 999)), PropertyRefusal::NoSuchValue);
    let lz4 = ZfsProp::Compression.desc().index_value("lz4").unwrap();
    assert_eq!(
        sent(&set("compression", "lz4").unwrap()),
        list(&[("compression", NewValue::Number(lz4))])
    );
    assert_eq!(
        sent(&set("compression", lz4).unwrap()),
        list(&[("compression", NewValue::Number(lz4))])
    );
}

#[test]
fn a_bool_is_on_or_off_and_a_value_read_is_set_as_it_was_read_but_for_a_list() {
    let on = ZfsProp::Atime.desc().index_value("on").unwrap();
    let off = ZfsProp::Atime.desc().index_value("off").unwrap();
    assert_eq!(
        sent(&set("atime", true).unwrap()),
        list(&[("atime", NewValue::Number(on))])
    );
    assert_eq!(
        sent(&set("atime", false).unwrap()),
        list(&[("atime", NewValue::Number(off))])
    );
    assert_eq!(refusal(set("logbias", true)), PropertyRefusal::NoSuchValue);
    let lz4 = ZfsProp::Compression.desc().index_value("lz4").unwrap();
    for (read, new) in [
        (Value::Index(lz4, Some("lz4")), NewValue::Number(lz4)),
        (Value::Number(1 << 30), NewValue::Number(1 << 30)),
        (Value::String("/mnt/x".to_owned()), NewValue::Text("/mnt/x".to_owned())),
    ] {
        assert_eq!(NewValue::try_from(&read), Ok(new));
    }
    for read in [Value::Names(vec!["tank/c".to_owned()]), Value::Guids(vec![1])] {
        assert_eq!(NewValue::try_from(&read), Err(PropertyRefusal::Readonly));
    }
}

#[test]
fn a_user_property_needs_a_name_the_kernel_takes_and_text_without_nul() {
    for name in [
        "owner",
        "Org.example:owner",
        "org.example:own er",
        &format!("org:{}", "x".repeat(252)),
    ] {
        assert_eq!(refusal(set(name, "alice")), PropertyRefusal::Unknown, "{name}");
    }
    assert!(set(&format!("org:{}", "x".repeat(251)), "alice").is_ok());
    assert_eq!(refusal(set("org.example:owner", 1)), PropertyRefusal::NeedsText);
    assert!(matches!(
        refusal(set("org.example:owner", "a\0b")),
        PropertyRefusal::BadValue(_)
    ));
    assert!(set("org.example:owner", "x".repeat(8000)).is_ok());
}

#[test]
fn native_text_longer_than_libzfs_takes_is_refused() {
    assert_eq!(refusal(set("context", "x".repeat(8192))), PropertyRefusal::TooLong);
    assert!(set("context", "x".repeat(8191)).is_ok());
}

#[test]
fn values_libzfs_refuses_that_the_kernel_would_store_unchecked_are_refused() {
    let refused: [(&str, NewValue); 4] = [
        ("special_small_blocks", NewValue::Number((1 << 24) + 1)),
        ("sharenfs", "rw,no_such_option".into()),
        ("sharenfs", "".into()),
        ("sharesmb", "name=share".into()),
    ];
    for (property, value) in refused {
        assert!(
            matches!(refusal(set(property, value.clone())), PropertyRefusal::BadValue(_)),
            "{property}={value:?}"
        );
    }
    let taken: [(&str, NewValue); 3] = [
        ("special_small_blocks", NewValue::Number(1 << 24)),
        ("sharenfs", "rw=@10.0.0.0/8,no_root_squash".into()),
        ("sharesmb", "on".into()),
    ];
    for (property, value) in taken {
        assert!(set(property, value.clone()).is_ok(), "{property}={value:?}");
    }
}

#[test]
fn values_the_kernel_refuses_with_a_bare_errno_are_refused_with_the_reason() {
    for (property, value) in [
        ("keylocation", "file://key"),
        ("keylocation", "file:///"),
        ("keylocation", "https://"),
        ("keylocation", "http://"),
        ("keylocation", "Prompt"),
        ("mlslabel", "none"),
    ] {
        assert!(
            matches!(refusal(set(property, value)), PropertyRefusal::BadValue(_)),
            "{property}={value}"
        );
    }
    for location in ["none", "prompt", "file:///key", "https://h", "http://h"] {
        assert!(set("keylocation", location).is_ok(), "{location}");
    }
}

#[test]
fn none_for_a_number_property_is_sent_as_libzfs_sends_it_and_auto_is_no_number() {
    assert_eq!(
        sent(&set("quota", "none").unwrap()),
        list(&[("quota", NewValue::Number(0))])
    );
    for limit in ["filesystem_limit", "snapshot_limit"] {
        assert_eq!(
            sent(&set(limit, "none").unwrap()),
            list(&[(limit, NewValue::Number(u64::MAX))])
        );
    }
    assert_eq!(refusal(set("quota", "auto")), PropertyRefusal::NeedsNumber);
}

#[test]
fn a_quota_of_0_is_refused_as_libzfs_refuses_it_and_a_reservation_of_0_is_none() {
    for quota in ["quota", "refquota"] {
        assert!(
            matches!(refusal(set(quota, 0)), PropertyRefusal::BadValue(_)),
            "{quota}"
        );
        assert_eq!(sent(&set(quota, 1).unwrap()), list(&[(quota, NewValue::Number(1))]));
    }
    for reservation in ["reservation", "refreservation"] {
        assert_eq!(
            sent(&set(reservation, 0).unwrap()),
            list(&[(reservation, NewValue::Number(0))])
        );
    }
    let mut pool = crate::SetPoolPropertiesArgs::new("tank");
    assert!(matches!(
        pool.set("dedup_table_quota", 0),
        Err(Error::PropertyRefused {
            reason: PropertyRefusal::BadValue(_),
            ..
        })
    ));
}

#[test]
fn copies_3_is_refused_on_an_encrypted_resource_whose_encryption_is_read_only_for_it() {
    let (zfs, log) = kernel(ZfsType::Filesystem, &[]);
    let copies = |resource: &'static str, copies: u64| {
        let mut args = SetResourcePropertiesArgs::new(resource);
        args.set("copies", copies).unwrap();
        zfs.set_resource_properties(&args)
    };
    let counts = || {
        let log = log.lock().unwrap();
        let reads = log
            .iter()
            .filter(|(ioc, simple, _)| *ioc == Ioc::ObjsetStats && !simple)
            .count();
        (reads, log.iter().filter(|(ioc, _, _)| *ioc == Ioc::SetProp).count())
    };
    assert_eq!(
        refusal(copies("tank/secret/fs", 3)),
        PropertyRefusal::BadValue("must be at most 2, since encrypted datasets cannot have 3 copies")
    );
    assert_eq!(counts(), (1, 0));
    copies("tank/ds", 3).unwrap();
    assert_eq!(counts(), (2, 1));
    copies("tank/secret/fs", 2).unwrap();
    assert_eq!(counts(), (2, 2));
}

#[test]
fn a_user_property_too_long_to_be_marked_inherited_is_refused_unless_its_received_value_is_asked_for() {
    let (zfs, log) = kernel(ZfsType::Filesystem, &[]);
    let longest = format!("user:{}", "a".repeat(242));
    let too_long = format!("user:{}", "a".repeat(243));
    let inherit = |property: &str, source| {
        zfs.inherit_resource_property(&InheritResourcePropertyArgs {
            resource: "tank/fs",
            property,
            source,
        })
    };
    assert_eq!(
        refusal(inherit(&too_long, InheritSource::Parent)),
        PropertyRefusal::TooLongToInherit
    );
    assert!(log.lock().unwrap().is_empty());
    inherit(&longest, InheritSource::Parent).unwrap();
    inherit(&too_long, InheritSource::Received).unwrap();
    let inherited = log
        .lock()
        .unwrap()
        .iter()
        .filter(|(ioc, _, _)| *ioc == Ioc::InheritProp)
        .count();
    assert_eq!(inherited, 2);
}

#[test]
fn a_property_that_is_not_inherited_is_refused_unless_its_received_value_is_asked_for() {
    let (zfs, log) = kernel(ZfsType::Volume, &[]);
    let inherit = |property: &'static str, source| {
        zfs.inherit_resource_property(&InheritResourcePropertyArgs {
            resource: "tank/vol",
            property,
            source,
        })
    };
    for (property, source) in [
        ("refreservation", InheritSource::Parent),
        ("volsize", InheritSource::Received),
        ("version", InheritSource::Received),
    ] {
        assert_eq!(
            refusal(inherit(property, source)),
            PropertyRefusal::NotInherited,
            "{property}"
        );
    }
    assert!(log.lock().unwrap().is_empty());
    inherit("refreservation", InheritSource::Received).unwrap();
    inherit("compression", InheritSource::Parent).unwrap();
    let inherited = log
        .lock()
        .unwrap()
        .iter()
        .filter(|(ioc, _, _)| *ioc == Ioc::InheritProp)
        .count();
    assert_eq!(inherited, 2);
}

#[test]
fn a_recordsize_must_be_a_power_of_two_and_a_mountpoint_none_legacy_or_absolute() {
    for size in [0, 256, 1000, 131071] {
        assert!(
            matches!(refusal(set("recordsize", size)), PropertyRefusal::BadValue(_)),
            "{size}"
        );
    }
    assert!(set("recordsize", 512).is_ok() && set("recordsize", 1 << 20).is_ok());
    for path in ["tank", "", &format!("/a/{}", "x".repeat(256))] {
        assert!(
            matches!(refusal(set("mountpoint", path)), PropertyRefusal::BadValue(_)),
            "{path}"
        );
    }
    for path in ["none", "legacy", "/", "/mnt//tank", &format!("/a/{}", "x".repeat(255))] {
        assert!(set("mountpoint", path).is_ok(), "{path}");
    }
}

#[test]
fn a_property_that_does_not_apply_to_the_kind_is_refused_before_anything_is_set() {
    let not_for = PropertyRefusal::NotFor;
    for (kind, property, value, inherit_refusal) in [
        (
            ZfsType::Volume,
            "atime",
            NewValue::from("off"),
            not_for(ZfsType::Volume),
        ),
        (
            ZfsType::Filesystem,
            "volsize",
            NewValue::Number(1 << 30),
            PropertyRefusal::NotInherited,
        ),
        (
            ZfsType::Snapshot,
            "compression",
            NewValue::from("lz4"),
            not_for(ZfsType::Snapshot),
        ),
        (
            ZfsType::Snapshot,
            "volsize",
            NewValue::Number(1 << 30),
            PropertyRefusal::NotInherited,
        ),
    ] {
        let (zfs, log) = kernel(kind, &[]);
        let args = set(property, value).unwrap();
        assert_eq!(
            refusal(zfs.set_resource_properties(&args)),
            PropertyRefusal::NotFor(kind),
            "{property}"
        );
        let inherit = InheritResourcePropertyArgs {
            resource: "tank/ds",
            property,
            ..Default::default()
        };
        assert_eq!(
            refusal(zfs.inherit_resource_property(&inherit)),
            inherit_refusal,
            "{property}"
        );
        assert!(
            log.lock().unwrap().iter().all(|(ioc, _, _)| *ioc == Ioc::ObjsetStats),
            "{property}"
        );
    }
    let (zfs, log) = kernel(ZfsType::Snapshot, &[]);
    zfs.set_resource_properties(&set("org.example:owner", "alice").unwrap())
        .unwrap();
    assert_eq!(log.lock().unwrap().last().unwrap().0, Ioc::SetProp);
}

#[test]
fn a_recordsize_larger_than_the_pools_largest_block_is_refused_before_anything_is_set() {
    let (zfs, log) = kernel(ZfsType::Filesystem, &[]);
    assert_eq!(
        refusal(zfs.set_resource_properties(&set("recordsize", 2 * LARGEST).unwrap())),
        PropertyRefusal::BlockTooLarge { largest: LARGEST }
    );
    let sent = |ioc| log.lock().unwrap().iter().filter(|(i, _, _)| *i == ioc).count();
    assert_eq!(sent(Ioc::SetProp), 0);
    zfs.set_resource_properties(&set("recordsize", LARGEST).unwrap())
        .unwrap();
    assert_eq!((sent(Ioc::PoolGetProps), sent(Ioc::SetProp)), (2, 1));
}

#[test]
fn a_property_given_twice_is_sent_once_with_its_last_value() {
    let mut args = SetResourcePropertiesArgs::new("tank/ds");
    args.set("quota", 1)
        .unwrap()
        .set("org.example:owner", "alice")
        .unwrap()
        .set("quota", 2)
        .unwrap();
    let expected = list(&[
        ("quota", NewValue::Number(2)),
        ("org.example:owner", NewValue::from("alice")),
    ]);
    assert_eq!(sent(&args), expected);
}

fn props(values: &[(ZfsProp, u64)]) -> ZfsProps {
    let mut values = values.to_vec();
    values.sort_by_key(|&(prop, _)| prop as usize);
    let mut props = ZfsProps::default();
    for (prop, n) in values {
        let value = Value::Index(n, prop.desc().index_name(n));
        props.set(
            prop,
            Prop {
                value,
                source: Source::Local,
            },
        );
    }
    props
}

#[test]
fn mount_flags_follow_the_filesystems_values_of_the_changed_properties_only() {
    use ZfsProp::{Atime as A, Devices, Exec, Readonly, Relatime as R, Setuid};
    let flags = |values: &[(ZfsProp, u64)], changed| MountFlags::new(&props(values), changed);
    let all = MOUNT_PROPS;
    let off = [(Readonly, 1), (Exec, 0), (Setuid, 0), (Devices, 0), (A, 0)];
    assert_eq!(
        flags(&off, all),
        MountFlags {
            set: MountAttr::RDONLY | MountAttr::NOEXEC | MountAttr::NOSUID | MountAttr::NODEV,
            clear: MountAttr::empty(),
            atime: Some(Atime::Noatime),
        }
    );
    let on = [(Readonly, 0), (Exec, 1), (Setuid, 1), (Devices, 1), (A, 1), (R, 0)];
    assert_eq!(
        flags(&on, all),
        MountFlags {
            set: MountAttr::empty(),
            clear: MountAttr::RDONLY | MountAttr::NOEXEC | MountAttr::NOSUID | MountAttr::NODEV,
            atime: Some(Atime::Strictatime),
        }
    );
    assert_eq!(
        flags(&[(A, 1), (R, 1)], ZfsPropSet::of(&[R])).atime,
        Some(Atime::Relatime)
    );
    let exec_only = flags(&off, ZfsPropSet::of(&[Exec]));
    assert_eq!(
        (exec_only.set, exec_only.clear, exec_only.atime),
        (MountAttr::NOEXEC, MountAttr::empty(), None)
    );
    assert_eq!(flags(&[], ZfsPropSet::of(&[Exec, A])).clear, MountAttr::NOEXEC);
}

#[test]
fn mounts_are_updated_only_for_mount_properties_the_kernel_set_on_a_filesystem() {
    let reads_props_after_setting = |kind, refuse, property: &str, value: &str| {
        let (zfs, log) = kernel(kind, refuse);
        let mut args = SetResourcePropertiesArgs::new("tank/ds");
        args.set("org.example:owner", "alice")
            .unwrap()
            .set(property, value)
            .unwrap();
        let result = zfs.set_resource_properties(&args);
        assert_eq!(result.is_err(), !refuse.is_empty(), "{result:?}");
        let calls: Vec<(Ioc, bool)> = log
            .lock()
            .unwrap()
            .iter()
            .map(|(ioc, simple, _)| (*ioc, *simple))
            .collect();
        calls.contains(&(Ioc::ObjsetStats, false))
    };
    assert!(reads_props_after_setting(ZfsType::Filesystem, &[], "exec", "off"));
    assert!(reads_props_after_setting(
        ZfsType::Filesystem,
        &["org.example:owner"],
        "exec",
        "off"
    ));
    assert!(!reads_props_after_setting(
        ZfsType::Filesystem,
        &["exec"],
        "exec",
        "off"
    ));
    assert!(!reads_props_after_setting(
        ZfsType::Filesystem,
        &[],
        "compression",
        "lz4"
    ));
    assert!(!reads_props_after_setting(ZfsType::Volume, &[], "readonly", "on"));
}

fn logged(log: &Log) -> Vec<String> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|(ioc, _, _)| *ioc == Ioc::LogHistory)
        .map(|(_, _, list)| list.lookup::<&str>("message").unwrap().to_owned())
        .collect()
}

#[test]
fn a_set_logs_its_line_right_after_its_ioctl_unless_it_failed_or_the_handle_logs_nothing() {
    let mut args = SetResourcePropertiesArgs::new("tank/ds");
    args.set("compression", "lz4")
        .unwrap()
        .set("user:note", "a \"b\"")
        .unwrap();
    let (zfs, log) = kernel_logging(Some("p: "), ZfsType::Filesystem, &[]);
    zfs.set_resource_properties(&args).unwrap();
    assert_eq!(
        logged(&log),
        [r#"p: zfs update tank/ds with properties: {"compression":"lz4","user:note":"a \"b\""}"#]
    );
    let iocs: Vec<Ioc> = log.lock().unwrap().iter().map(|(ioc, _, _)| *ioc).collect();
    assert_eq!(iocs[iocs.len() - 2..], [Ioc::SetProp, Ioc::LogHistory]);
    let (zfs, log) = kernel_logging(Some("p: "), ZfsType::Filesystem, &["compression"]);
    zfs.set_resource_properties(&args).unwrap_err();
    assert!(logged(&log).is_empty());
    let (zfs, log) = kernel(ZfsType::Filesystem, &[]);
    zfs.set_resource_properties(&args).unwrap();
    assert!(logged(&log).is_empty());
}

#[test]
fn an_inherit_logs_the_received_flag_before_the_property() {
    let (zfs, log) = kernel_logging(Some("p: "), ZfsType::Filesystem, &[]);
    for source in [InheritSource::Parent, InheritSource::Received] {
        zfs.inherit_resource_property(&InheritResourcePropertyArgs {
            resource: "tank/ds",
            property: "compression",
            source,
        })
        .unwrap();
    }
    assert_eq!(
        logged(&log),
        [
            "p: zfs inherit compression tank/ds",
            "p: zfs inherit -S compression tank/ds"
        ]
    );
}

const GIB: u64 = 1 << 30;
const VOLBLOCK: u64 = 16 * 1024;

type Calls = Arc<Mutex<Vec<(Ioc, NvList, String)>>>;

fn volume_kernel(
    size: u64,
    reservation: Option<(u64, &'static str)>,
    refuse: Vec<(&'static str, Errno)>,
) -> (Zfs, Calls) {
    volume_kernel_logging(None, size, reservation, refuse)
}

fn volume_kernel_logging(
    prefix: Option<&str>,
    size: u64,
    reservation: Option<(u64, &'static str)>,
    refuse: Vec<(&'static str, Errno)>,
) -> (Zfs, Calls) {
    let calls = Calls::default();
    let seen = Arc::clone(&calls);
    let zfs = Zfs::fake_logging(prefix, move |ioc, cmd, src, dst| match ioc {
        Ioc::ObjsetStats => {
            cmd.zc_objset_stats.dds_type = DMU_OST_ZVOL;
            if cmd.zc_simple != 0 {
                return Ok(());
            }
            let mut props = NvList::new();
            let mut entry =
                |prop: &str, value: u64, source: Option<&str>| props.push(prop, prop_entry(value, source)).unwrap();
            entry("volsize", size, None);
            entry("volblocksize", VOLBLOCK, None);
            if let Some((value, source)) = reservation {
                entry("refreservation", value, Some(source));
            }
            put_nvlist(cmd, dst, &props)
        }
        Ioc::PoolStats => put_nvlist(cmd, dst, &config(vec![raidz(1, 12, 3)])),
        Ioc::SetProp => {
            let sent = NvList::unpack(src).unwrap();
            seen.lock().unwrap().push((ioc, sent.clone(), String::new()));
            let mut errors = NvList::new();
            for (name, errno) in &refuse {
                if sent.contains(name) {
                    errors.push(name, errno.0).unwrap();
                }
            }
            put_nvlist(cmd, dst, &errors)?;
            match refuse.iter().find(|(name, _)| sent.contains(name)) {
                Some((_, errno)) => Err(*errno),
                None => Ok(()),
            }
        }
        Ioc::InheritProp => {
            let prop = truenas_zfs_ioctl::testing::value(cmd);
            seen.lock()
                .unwrap()
                .push((ioc, NvList::new(), format!("{prop} received={}", cmd.zc_cookie)));
            Ok(())
        }
        Ioc::LogHistory => {
            let message = NvList::unpack(src)
                .unwrap()
                .lookup::<&str>("message")
                .unwrap()
                .to_owned();
            seen.lock().unwrap().push((ioc, NvList::new(), message));
            put_nvlist(cmd, dst, &NvList::new())
        }
        _ => panic!("unexpected {ioc}"),
    });
    (zfs, calls)
}

fn auto(size: u64) -> u64 {
    let config = PoolConfig::new(Ioc::PoolStats, &config(vec![raidz(1, 12, 3)])).unwrap();
    auto_reservation(&config.vdev_tree.children, size, VOLBLOCK)
}

fn set_volume(zfs: &Zfs, pairs: &[(&str, NewValue)]) -> Result<(), Error> {
    let mut args = SetResourcePropertiesArgs::new("tank/vol");
    for (name, value) in pairs {
        args.set(name, value.clone()).unwrap();
    }
    zfs.set_resource_properties(&args)
}

fn number(n: u64) -> NewValue {
    NewValue::Number(n)
}

fn calls(calls: &Calls) -> Vec<(Ioc, NvList, String)> {
    std::mem::take(&mut *calls.lock().unwrap())
}

fn set_call(pairs: &[(&str, NewValue)]) -> (Ioc, NvList, String) {
    (Ioc::SetProp, list(pairs), String::new())
}

#[test]
fn a_thick_volume_that_grows_keeps_reserving_what_auto_gives_and_a_sparse_one_stays_sparse() {
    let (thick, log) = volume_kernel(GIB, Some((auto(GIB), "tank/vol")), vec![]);
    set_volume(&thick, &[("volsize", number(2 * GIB))]).unwrap();
    assert_eq!(
        calls(&log),
        [set_call(&[
            ("volsize", number(2 * GIB)),
            ("refreservation", number(auto(2 * GIB)))
        ])]
    );
    set_volume(&thick, &[("volsize", number(2 * GIB)), ("refreservation", number(GIB))]).unwrap();
    assert_eq!(
        calls(&log),
        [set_call(&[
            ("volsize", number(2 * GIB)),
            ("refreservation", number(GIB))
        ])]
    );
    let (sparse, log) = volume_kernel(GIB, None, vec![]);
    set_volume(&sparse, &[("volsize", number(2 * GIB))]).unwrap();
    assert_eq!(calls(&log), [set_call(&[("volsize", number(2 * GIB))])]);
    let (short, log) = volume_kernel(GIB, Some((auto(GIB) - 1, "tank/vol")), vec![]);
    set_volume(&short, &[("volsize", number(2 * GIB))]).unwrap();
    assert_eq!(calls(&log), [set_call(&[("volsize", number(2 * GIB))])]);
}

#[test]
fn refreservation_auto_is_worked_out_for_the_new_or_current_size_and_refused_for_a_filesystem() {
    let (zfs, log) = volume_kernel(GIB, None, vec![]);
    let auto_text = NewValue::Text("auto".to_owned());
    set_volume(&zfs, &[("refreservation", auto_text.clone())]).unwrap();
    assert_eq!(calls(&log), [set_call(&[("refreservation", number(auto(GIB)))])]);
    set_volume(
        &zfs,
        &[("refreservation", auto_text.clone()), ("volsize", number(3 * GIB))],
    )
    .unwrap();
    assert_eq!(
        calls(&log),
        [set_call(&[
            ("volsize", number(3 * GIB)),
            ("refreservation", number(auto(3 * GIB)))
        ])]
    );
    let (filesystem, log) = kernel(ZfsType::Filesystem, &[]);
    let mut args = SetResourcePropertiesArgs::new("tank/ds");
    args.set("refreservation", "auto").unwrap();
    assert_eq!(
        refusal(filesystem.set_resource_properties(&args)),
        PropertyRefusal::BadValue("can be auto only for a volume")
    );
    assert!(!log.lock().unwrap().iter().any(|(ioc, ..)| *ioc == Ioc::SetProp));
}

#[test]
fn a_volsize_the_volume_has_already_is_neither_sent_nor_logged_so_a_read_only_volume_takes_the_rest() {
    let read_only = vec![("volsize", Errno::EROFS)];
    let (zfs, log) = volume_kernel(GIB, Some((auto(GIB), "tank/vol")), read_only.clone());
    set_volume(&zfs, &[("volsize", number(GIB)), ("readonly", number(0))]).unwrap();
    assert_eq!(calls(&log), [set_call(&[("readonly", number(0))])]);
    set_volume(&zfs, &[("volsize", number(GIB))]).unwrap();
    assert_eq!(calls(&log), [set_call(&[])]);
    let auto_text = NewValue::Text("auto".to_owned());
    set_volume(&zfs, &[("volsize", number(GIB)), ("refreservation", auto_text)]).unwrap();
    assert_eq!(calls(&log), [set_call(&[("refreservation", number(auto(GIB)))])]);
    let grow = set_volume(&zfs, &[("volsize", number(2 * GIB))]);
    assert_eq!(grow.unwrap_err().errno(), Some(Errno::EROFS));
    let (zfs, log) = volume_kernel_logging(Some("p: "), GIB, None, read_only);
    let note = ("user:note", NewValue::Text("x".to_owned()));
    set_volume(&zfs, &[("volsize", number(GIB)), note.clone()]).unwrap();
    assert_eq!(
        calls(&log),
        [
            set_call(&[note]),
            (
                Ioc::LogHistory,
                NvList::new(),
                r#"p: zfs update tank/vol with properties: {"user:note":"x"}"#.to_owned()
            )
        ]
    );
}

#[test]
fn the_half_of_a_volume_change_the_kernel_made_is_undone_when_it_refused_the_other_as_zfs_set_does() {
    let grow = [("volsize", number(2 * GIB))];
    let grown = [("volsize", number(2 * GIB)), ("refreservation", number(auto(2 * GIB)))];
    let (zfs, log) = volume_kernel(
        GIB,
        Some((auto(GIB), "tank/vol")),
        vec![("refreservation", Errno::ENOSPC)],
    );
    let err = set_volume(&zfs, &grow).unwrap_err();
    assert_eq!(err.errno(), Some(Errno::ENOSPC));
    assert_eq!(calls(&log), [set_call(&grown), set_call(&[("volsize", number(GIB))])]);
    let (zfs, log) = volume_kernel(GIB, Some((auto(GIB), "tank/vol")), vec![("volsize", Errno::EINVAL)]);
    assert_eq!(set_volume(&zfs, &grow).unwrap_err().errno(), Some(Errno::EINVAL));
    assert_eq!(
        calls(&log),
        [set_call(&grown), set_call(&[("refreservation", number(auto(GIB)))])]
    );
    let (zfs, log) = volume_kernel(GIB, Some((auto(GIB), "$recvd")), vec![("volsize", Errno::EINVAL)]);
    assert_eq!(set_volume(&zfs, &grow).unwrap_err().errno(), Some(Errno::EINVAL));
    assert_eq!(
        calls(&log),
        [
            set_call(&grown),
            (Ioc::InheritProp, NvList::new(), "refreservation received=1".to_owned())
        ]
    );
    let (zfs, log) = volume_kernel(GIB, None, vec![("volsize", Errno::EINVAL)]);
    let auto_text = NewValue::Text("auto".to_owned());
    assert!(set_volume(&zfs, &[("volsize", number(2 * GIB)), ("refreservation", auto_text)]).is_err());
    assert_eq!(
        calls(&log),
        [
            set_call(&grown),
            (Ioc::InheritProp, NvList::new(), "refreservation received=1".to_owned())
        ]
    );
}

#[test]
fn a_history_line_shows_each_value_as_it_was_given_as_truenas_pylibzfs_logs_it() {
    let mut args = SetResourcePropertiesArgs::new("tank/ds");
    args.set("quota", "none")
        .unwrap()
        .set("compression", "gzip-6")
        .unwrap()
        .set("recordsize", 131_072)
        .unwrap()
        .set("atime", 0)
        .unwrap();
    let (zfs, log) = kernel_logging(Some("p: "), ZfsType::Filesystem, &[]);
    zfs.set_resource_properties(&args).unwrap();
    assert_eq!(
        logged(&log),
        [concat!(
            r#"p: zfs update tank/ds with properties: "#,
            r#"{"quota":"none","compression":"gzip-6","recordsize":"131072","atime":"off"}"#
        )]
    );
}
