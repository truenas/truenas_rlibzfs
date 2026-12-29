// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use truenas_zfs_ioctl::testing::{MODULE_DIR, sysfs_only};
use truenas_zfs_ioctl::{PropertyClass, PropertyInfo, ZfsDevice};

use super::*;

pub(crate) fn proporacle(args: &[&str], input: &[u8]) -> Option<String> {
    let Some(path) = std::env::var_os("TRUENAS_RLIBZFS_PROPORACLE") else {
        assert!(
            std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_PROPORACLE").is_none(),
            "TRUENAS_RLIBZFS_REQUIRE_PROPORACLE is set but TRUENAS_RLIBZFS_PROPORACLE is not"
        );
        eprintln!("skipped: TRUENAS_RLIBZFS_PROPORACLE does not name a proporacle binary");
        return None;
    };
    let mut child = Command::new(&path)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("cannot run {path:?}: {e}"));
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success(), "{path:?} failed: {}", out.status);
    Some(String::from_utf8(out.stdout).unwrap())
}

pub(crate) fn pylibzfs(script: &str) -> Option<String> {
    let out = Command::new("python3").args(["-c", script]).output().ok();
    match out {
        Some(out) if out.status.success() => Some(String::from_utf8(out.stdout).unwrap()),
        out => {
            let why = out.map_or_else(
                || "python3 cannot run".to_owned(),
                |out| String::from_utf8_lossy(&out.stderr).into_owned(),
            );
            assert!(
                std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_PYLIBZFS").is_none(),
                "TRUENAS_RLIBZFS_REQUIRE_PYLIBZFS is set but truenas_pylibzfs failed: {why}"
            );
            eprintln!("skipped: truenas_pylibzfs failed: {why}");
            None
        }
    }
}

pub(super) fn table<P: Property>(hidden: &'static [(usize, PropDesc)]) -> Vec<&'static PropDesc> {
    let mut out: Vec<&PropDesc> = P::all().iter().map(|p| p.desc()).collect();
    for (at, desc) in hidden {
        out.insert(*at, desc);
    }
    out
}

fn tables() -> [(&'static str, PropertyClass, Vec<&'static PropDesc>); 3] {
    [
        ("dataset", PropertyClass::Dataset, table::<ZfsProp>(&resource::HIDDEN)),
        ("pool", PropertyClass::Pool, table::<PoolProp>(&pool::HIDDEN)),
        ("vdev", PropertyClass::Vdev, table::<VdevProp>(&vdev::HIDDEN)),
    ]
}

fn render(class: &str, table: &[&PropDesc]) -> Vec<String> {
    table
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let kind = d.prop_type as u8;
            let attr = d.attr as u8;
            let mut line = format!(
                "{class}\t{i}\t{}\t{kind}\t{}\t{}\t{attr}\t{}\t{}",
                d.name,
                d.default_number,
                d.default_string.unwrap_or("(null)"),
                d.types.bits(),
                u8::from(d.visible)
            );
            for index in d.values {
                line.push_str(&format!("\t{}={}", index.name, index.value));
            }
            line
        })
        .collect()
}

#[test]
fn property_tables_match_the_zfs_tree() {
    let Some(oracle) = proporacle(&[], b"") else { return };
    let tree: Vec<String> = oracle
        .lines()
        .filter(|line| !line.starts_with("feature\t"))
        .map(|line| {
            let mut fields: Vec<&str> = line.split('\t').collect();
            fields.remove(9);
            fields.join("\t")
        })
        .collect();
    let ours: Vec<String> = tables()
        .iter()
        .flat_map(|(class, _, table)| render(class, table))
        .collect();
    for (tree, ours) in tree.iter().zip(&ours) {
        assert_eq!(ours, tree);
    }
    assert_eq!(ours.len(), tree.len());
}

fn module_info(desc: &PropDesc, class: PropertyClass) -> PropertyInfo {
    const SHOWN: [(ZfsTypes, &str); 4] = [
        (ZfsTypes::FILESYSTEM, "filesystem"),
        (ZfsTypes::SNAPSHOT, "snapshot"),
        (ZfsTypes::VOLUME, "volume"),
        (ZfsTypes::BOOKMARK, "bookmark"),
    ];
    let default = match desc.prop_type {
        PropertyType::Number => desc.default_number.to_string(),
        PropertyType::String => desc.default_string.unwrap_or("").to_owned(),
        PropertyType::Index => desc.index_name(desc.default_number).unwrap_or("").to_owned(),
    };
    PropertyInfo {
        name: desc.name.to_owned(),
        prop_type: desc.prop_type,
        default,
        values: String::new(),
        readonly: desc.attr == PropAttr::Readonly,
        setonce: desc.attr == PropAttr::Onetime,
        visible: desc.visible,
        datasets: match class {
            PropertyClass::Dataset => SHOWN
                .iter()
                .filter(|(t, _)| desc.types.contains(*t))
                .map(|(_, name)| (*name).to_owned())
                .collect(),
            PropertyClass::Pool | PropertyClass::Vdev => Vec::new(),
        },
    }
}

fn check_module(dev: &ZfsDevice, class: PropertyClass, table: &[&PropDesc]) {
    let mut loaded = dev.supported_properties(class).unwrap();
    for info in &mut loaded {
        info.values.clear();
    }
    let mut ours: Vec<PropertyInfo> = table.iter().map(|desc| module_info(desc, class)).collect();
    ours.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(loaded, ours);
}

#[test]
fn property_tables_match_the_loaded_module() {
    if !Path::new(MODULE_DIR).exists() {
        assert!(
            std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_ZFS").is_none(),
            "TRUENAS_RLIBZFS_REQUIRE_ZFS is set but {MODULE_DIR} does not exist"
        );
        eprintln!("skipped: {MODULE_DIR} does not exist");
        return;
    }
    let dev = sysfs_only().unwrap();
    for (_, class, table) in tables() {
        check_module(&dev, class, &table);
    }
}

#[test]
fn no_hidden_property_is_a_member_of_a_public_enum() {
    let public = ZfsProp::ALL.iter().map(|p| p.desc());
    let public = public.chain(PoolProp::ALL.iter().map(|p| p.desc()));
    let hidden: Vec<&str> = public
        .chain(VdevProp::ALL.iter().map(|p| p.desc()))
        .filter(|desc| !desc.visible)
        .map(|desc| desc.name)
        .collect();
    assert_eq!(hidden, [""; 0]);
}

#[test]
fn an_index_value_is_named_by_its_first_name() {
    let compression = ZfsProp::Compression.desc();
    assert_eq!(compression.index_name(10), Some("gzip"));
    assert_eq!(compression.index_value("gzip-6"), Some(10));
    assert_eq!(ZfsProp::Aclinherit.desc().index_name(4), Some("restricted"));
    assert_eq!(ZfsProp::Volmode.desc().index_name(1), Some("full"));
    assert_eq!(ZfsProp::Compression.desc().index_name(4), None);
}

#[test]
fn names_are_user_properties_only_with_a_colon_and_valid_characters() {
    assert!(is_user_prop("user:sent"));
    assert!(is_user_prop("com.ixsystems:a-b_c.d"));
    assert!(!is_user_prop("compression"));
    assert!(!is_user_prop("User:x"));
    assert!(!is_user_prop("user:a b"));
}

fn pool_list(entries: &[(&str, Option<u64>)]) -> NvList {
    let mut list = NvList::new();
    for &(name, source) in entries {
        let mut entry = NvList::new();
        entry.push("value", 1u64).unwrap();
        if let Some(source) = source {
            entry.push("source", source).unwrap();
        }
        list.push(name, entry).unwrap();
    }
    list
}

#[test]
fn a_pool_property_has_the_source_the_kernel_sends_or_the_default_source_when_left_out() {
    let list = pool_list(&[
        ("delegation", None),
        ("autoreplace", Some(1)),
        ("failmode", Some(2)),
        ("listsnapshots", Some(4)),
        ("autoexpand", Some(8)),
        ("readonly", Some(16)),
        ("multihost", Some(32)),
    ]);
    let props = kernel_props::<PoolProp>(Ioc::PoolGetProps, std::slice::from_ref(&list), &[]).unwrap();
    for (prop, source) in [
        (PoolProp::Delegation, Source::None),
        (PoolProp::Autoreplace, Source::None),
        (PoolProp::Failuremode, Source::Default),
        (PoolProp::Listsnaps, Source::Temporary),
        (PoolProp::Autoexpand, Source::Local),
        (PoolProp::Readonly, Source::Inherited(String::new())),
        (PoolProp::Multihost, Source::Received),
        (PoolProp::Autotrim, Source::Default),
    ] {
        assert_eq!(props.get(prop).unwrap().source, source, "{prop}");
    }
    assert_eq!(
        props.get(PoolProp::Autotrim).unwrap().value,
        Value::Index(0, Some("off"))
    );
    assert_eq!(props.get(PoolProp::Altroot), None);
    let bad = pool_list(&[("autotrim", Some(3))]);
    let result = kernel_props::<PoolProp>(Ioc::PoolGetProps, std::slice::from_ref(&bad), &[]);
    assert!(matches!(result, Err(Error::BadReply { .. })));
}
