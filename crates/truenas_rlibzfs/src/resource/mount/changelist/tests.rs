// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CString;

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{ObjsetStats, ObjsetType};

use super::*;
use crate::snapshot::model::prop_entry;

fn read(name: &str, source: Option<&str>, redacted: bool, set: &[(&str, NvValue)]) -> Read {
    let mut list = NvList::new();
    let mut entry =
        |prop: &str, value: NvValue, source: &str| list.push(prop, prop_entry(value, Some(source))).unwrap();
    if let Some(source) = source {
        let value = if source == name {
            format!("/m/{name}")
        } else {
            "/m".to_owned()
        };
        entry("mountpoint", NvValue::String(CString::new(value).unwrap()), source);
    }
    for (prop, value) in set {
        entry(prop, value.clone(), name);
    }
    let stats = ObjsetStats {
        guid: 1,
        creation_txg: 1,
        objset_type: ObjsetType::Filesystem,
        is_snapshot: false,
        inconsistent: false,
        redacted,
        num_clones: 0,
        origin: None,
        encrypted: None,
    };
    mount_read(name, &stats, Some(&list), None).unwrap()
}

fn text(value: &str) -> NvValue {
    NvValue::String(CString::new(value).unwrap())
}

#[test]
fn a_change_moves_the_resource_and_what_takes_its_mountpoint_from_it_but_not_what_beneath_has_its_own() {
    let reads = [
        read("tank/t", Some("tank"), false, &[]),
        read("tank/t/a", Some("tank"), false, &[]),
        read("tank/t/a/x", Some("tank"), false, &[]),
        read("tank/t/b", Some("tank/t/b"), false, &[]),
        read("tank/t/b/y", Some("tank/t/b"), false, &[]),
        read("tank/t/c", Some("$recvd"), false, &[]),
        read("tank/t/c/z", Some("tank"), false, &[]),
        read("tank/t/d", None, false, &[]),
    ];
    let names: Vec<&str> = moved(&reads).iter().map(|read| read.name.as_str()).collect();
    assert_eq!(names, ["tank/t", "tank/t/a", "tank/t/a/x", "tank/t/d"]);
}

#[test]
fn the_old_mount_point_goes_only_when_the_resource_could_be_mounted_there_and_took_it_from_its_parent() {
    let off = [("canmount", NvValue::Uint64(0))];
    let legacy = [("mountpoint", text("legacy"))];
    let cases = [
        (read("tank/t", Some("tank"), false, &[]), Some("/m/t")),
        (read("tank/t", None, false, &[]), Some("/tank/t")),
        (read("tank/t", Some("tank/t"), false, &[]), None),
        (read("tank/t", Some("$recvd"), false, &[]), None),
        (read("tank/t", Some("tank"), false, &off), None),
        (read("tank/t", Some("tank"), true, &[]), None),
        (read("tank/t", None, false, &legacy), None),
    ];
    for (at, (read, expected)) in cases.iter().enumerate() {
        assert_eq!(old_point(read).as_deref(), *expected, "case {at}");
    }
}

#[test]
fn a_filesystem_is_mounted_again_when_it_was_or_when_canmount_on_puts_it_at_a_new_mountpoint_unless_zfs_mount_skips_it()
{
    let noauto = [("canmount", NvValue::Uint64(2))];
    let off = [("canmount", NvValue::Uint64(0))];
    let locked = [("encryption", NvValue::Uint64(8)), ("keystatus", NvValue::Uint64(1))];
    let legacy = [("mountpoint", text("legacy"))];
    let fs = |set| read("tank/t", Some("tank"), false, set);
    let cases: [(Read, bool, bool, bool, bool); 10] = [
        (fs(&[]), true, false, false, true),
        (fs(&noauto), true, false, false, true),
        (fs(&[]), false, true, true, true),
        (fs(&noauto), false, true, true, false),
        (fs(&[]), false, true, false, false),
        (fs(&[]), false, false, true, false),
        (fs(&off), true, true, true, false),
        (fs(&locked), true, true, true, false),
        (fs(&legacy), true, true, true, false),
        (read("tank/t", Some("tank"), true, &[]), true, true, true, false),
    ];
    for (at, (read, was_mounted, mountpoint, changed, expected)) in cases.iter().enumerate() {
        let planned = again(read, *was_mounted, *mountpoint, *changed, false);
        assert_eq!(planned.is_some(), *expected, "case {at}");
    }
    let planned = again(&fs(&[]), true, true, true, true).unwrap();
    assert_eq!(planned.point, "/m/t");
    assert!(planned.settings.attr.contains(truenas_ros::mount::MountAttr::RDONLY));
}
