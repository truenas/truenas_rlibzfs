// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};
use truenas_ros::mount::MountAttr;
use truenas_zfs_ioctl::{ObjsetStats, ObjsetType};

use super::*;
use crate::resource::mounts::fake;
use crate::snapshot::model::{Model, kernel, prop_entry, state};

fn stats(objset_type: ObjsetType, is_snapshot: bool, redacted: bool) -> ObjsetStats {
    ObjsetStats {
        guid: 1,
        creation_txg: 1,
        objset_type,
        is_snapshot,
        inconsistent: false,
        redacted,
        num_clones: 0,
        origin: None,
        encrypted: None,
    }
}

fn listed(resource: &str, set: &[(&str, NvValue)]) -> NvList {
    let mut list = NvList::new();
    for (name, value) in set {
        list.push(name, prop_entry(value.clone(), Some(resource))).unwrap();
    }
    list
}

fn filesystem(name: &str, set: &[(&str, NvValue)]) -> Read {
    let list = listed(name, set);
    mount_read(name, &stats(ObjsetType::Filesystem, false, false), Some(&list), None).unwrap()
}

fn n(value: u64) -> NvValue {
    NvValue::Uint64(value)
}

fn s(value: &str) -> NvValue {
    NvValue::String(std::ffi::CString::new(value).unwrap())
}

fn options(settings: &Settings) -> Vec<String> {
    settings
        .options
        .iter()
        .map(|(key, value)| match value {
            None => (*key).to_owned(),
            Some(value) => format!("{key}={value}"),
        })
        .collect()
}

#[test]
fn a_mount_point_through_a_parent_that_does_not_exist_yet_is_made_as_mkdirp_makes_it() {
    let root = truenas_ros::tempdir().unwrap();
    let ino = |fd: BorrowedFd<'_>| statx(fd, "", AtFlags::AT_EMPTY_PATH, StatxMask::INO).unwrap().ino();
    for (point, made) in [("x/a/../b", "x/b"), ("x/c/d/../../e/.", "x/e"), ("x/../f", "f")] {
        let point = root.path().join(point);
        let dir = mount_point_dir(&point).unwrap();
        let made = std::fs::File::open(root.path().join(made)).unwrap();
        assert_eq!(ino(dir.as_fd()), ino(made.as_fd()), "{point:?}");
    }
    let mut names: Vec<_> = std::fs::read_dir(root.path().join("x"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["a", "b", "c", "e"]);
    assert!(root.path().join("x/c/d").is_dir());
    assert!(root.path().join("f").is_dir());
}

#[test]
fn a_mount_point_too_long_for_fsconfig_goes_without_mntpoint() {
    let props = filesystem("tank/fs", &[]).props;
    for (len, sent) in [(255, true), (256, false)] {
        let point = format!("/{}", "p".repeat(len - 1));
        let settings = settings(&props, false, &MountOptions::default(), &point);
        let mntpoint = format!("mntpoint={point}");
        assert_eq!(options(&settings).contains(&mntpoint), sent, "{len}");
    }
}

#[test]
fn a_mount_takes_each_propertys_option_and_flag_but_those_given_and_a_read_only_pool_mounts_read_only() {
    let point = "/tank/fs";
    let none = MountOptions::default();
    let plain = settings(&filesystem("tank/fs", &[]).props, false, &none, point);
    assert_eq!(
        options(&plain),
        [
            "atime",
            "relatime",
            "dev",
            "exec",
            "rw",
            "suid",
            "nomand",
            "mntpoint=/tank/fs"
        ]
    );
    assert_eq!(plain.attr, MountAttr::empty());
    let set = filesystem(
        "tank/fs",
        &[
            ("relatime", n(0)),
            ("devices", n(0)),
            ("exec", n(0)),
            ("setuid", n(0)),
            ("readonly", n(1)),
            ("nbmand", n(1)),
        ],
    );
    let strict = settings(&set.props, false, &none, point);
    assert_eq!(
        options(&strict),
        [
            "atime",
            "strictatime",
            "nodev",
            "noexec",
            "ro",
            "nosuid",
            "mand",
            "mntpoint=/tank/fs"
        ]
    );
    let flags = MountAttr::RDONLY | MountAttr::NOSUID | MountAttr::NODEV | MountAttr::NOEXEC | MountAttr::STRICTATIME;
    assert_eq!(strict.attr, flags);
    for set in [&[("atime", n(0))][..], &[("atime", n(0)), ("relatime", n(0))]] {
        let off = settings(&filesystem("tank/fs", set).props, false, &none, point);
        assert_eq!(options(&off)[..2], ["noatime", "dev"]);
        assert_eq!(off.attr, MountAttr::NOATIME);
    }
    let given = MountOptions {
        atime: Some(true),
        relatime: Some(true),
        exec: Some(true),
        readonly: Some(false),
        xattr: Some(MountXattr::Dir),
        ..MountOptions::default()
    };
    let replaced = settings(&set.props, true, &given, point);
    assert_eq!(
        options(&replaced),
        [
            "atime",
            "relatime",
            "nodev",
            "exec",
            "ro",
            "nosuid",
            "mand",
            "dirxattr",
            "mntpoint=/tank/fs"
        ]
    );
    assert_eq!(replaced.attr, MountAttr::RDONLY | MountAttr::NOSUID | MountAttr::NODEV);
}

#[test]
fn a_selinux_context_replaces_the_other_three_and_each_of_those_set_goes_with_the_mount() {
    let none = MountOptions::default();
    let contexts = |set: &[(&str, NvValue)]| {
        let options = options(&settings(&filesystem("tank/fs", set).props, false, &none, "/tank/fs"));
        options[7..options.len() - 1].to_vec()
    };
    assert!(contexts(&[]).is_empty());
    assert_eq!(
        contexts(&[("fscontext", s("f")), ("rootcontext", s("r"))]),
        ["fscontext=f", "rootcontext=r"]
    );
    assert_eq!(contexts(&[("context", s("c")), ("defcontext", s("d"))]), ["context=c"]);
}

type Decision = Result<Option<(String, Option<String>)>, ResourceRefusal>;

#[test]
fn what_zfs_mount_refuses_is_refused_when_named_and_skipped_beneath_or_mounted_again_and_noauto_skipped_only_beneath() {
    let args = MountResourceArgs {
        resource: "tank/fs",
        ..MountResourceArgs::default()
    };
    let decide = |read: &Read, args: &MountResourceArgs<'_>, asked| -> Decision {
        plan(read, args, false, asked).map(|planned| planned.map(|planned| (planned.point, planned.key_root)))
    };
    let mounted: Decision = Ok(Some(("/tank/fs".to_owned(), None)));
    let locked: &[(&str, NvValue)] = &[("encryption", n(8)), ("keystatus", n(1)), ("encryptionroot", s("tank"))];
    let cases: [(&[(&str, NvValue)], Decision); 5] = [
        (&[("canmount", n(0))], Err(ResourceRefusal::CanmountOff)),
        (&[("canmount", n(2))], mounted.clone()),
        (
            &[("mountpoint", s("none"))],
            Err(ResourceRefusal::NoMountpoint("none".to_owned())),
        ),
        (
            &[("mountpoint", s("legacy"))],
            Err(ResourceRefusal::NoMountpoint("legacy".to_owned())),
        ),
        (locked, Err(ResourceRefusal::KeyNotLoaded)),
    ];
    for (set, expected) in cases {
        let read = filesystem("tank/fs", set);
        assert_eq!(decide(&read, &args, Asked::Named), expected, "{set:?}");
        assert_eq!(decide(&read, &args, Asked::Beneath), Ok(None), "{set:?} beneath");
        assert_eq!(
            decide(&read, &args, Asked::Again),
            expected.or(Ok(None)),
            "{set:?} again"
        );
    }
    let forced = MountResourceArgs { force: true, ..args };
    assert_eq!(
        decide(&filesystem("tank/fs", &[("canmount", n(0))]), &forced, Asked::Named),
        mounted
    );
    let loading = MountResourceArgs { load_key: true, ..args };
    assert_eq!(
        decide(&filesystem("tank/fs", locked), &loading, Asked::Beneath),
        Ok(Some(("/tank/fs".to_owned(), Some("tank".to_owned()))))
    );
    let list = NvList::new();
    let redacted = mount_read(
        "tank/fs",
        &stats(ObjsetType::Filesystem, false, true),
        Some(&list),
        None,
    )
    .unwrap();
    assert_eq!(decide(&redacted, &args, Asked::Named), Err(ResourceRefusal::Redacted));
    assert_eq!(decide(&redacted, &forced, Asked::Named), mounted);
    let snapshot = mount_read(
        "tank/fs@s",
        &stats(ObjsetType::Filesystem, true, false),
        Some(&list),
        None,
    )
    .unwrap();
    let at = |mount_point| MountResourceArgs {
        mount_point: Some(mount_point),
        ..args
    };
    assert_eq!(
        decide(&snapshot, &args, Asked::Named),
        Err(ResourceRefusal::NoMountpoint("-".to_owned()))
    );
    assert_eq!(
        decide(&snapshot, &at("/mnt/s"), Asked::Named),
        Ok(Some(("/mnt/s".to_owned(), None)))
    );
    for bad in ["mnt/s", "/"] {
        assert_eq!(
            decide(&snapshot, &at(bad), Asked::Named),
            Err(ResourceRefusal::BadMountPoint(bad.to_owned()))
        );
    }
}

#[test]
fn a_tree_is_mounted_a_mount_point_before_those_beneath_it_and_right_after_it_and_what_is_mounted_is_left() {
    let at = |name: &str, point: &str| filesystem(name, &[("mountpoint", s(point))]);
    let reads = [
        (at("tank", "/tank"), false),
        (at("tank/a-b", "/tank/a-b"), false),
        (at("tank/b", "/tank/b"), true),
        (at("tank/a", "/tank/a"), false),
        (at("tank/a/x", "/tank/a/x"), false),
    ];
    let args = MountResourceArgs {
        resource: "tank",
        recursive: true,
        ..MountResourceArgs::default()
    };
    let planned = plan_mounts(&reads, &args, false).unwrap();
    let order: Vec<&str> = planned.iter().map(|planned| planned.name.as_str()).collect();
    assert_eq!(order, ["tank", "tank/a", "tank/a/x", "tank/a-b"]);
}

#[test]
fn mounts_are_unmounted_a_mount_point_after_those_beneath_it_and_the_newer_of_two_at_one_point_first() {
    let mount = |id, point: &str| ResourceMount {
        id,
        point: point.into(),
        source: "tank".to_owned(),
    };
    let mut mounts = [
        mount(1, "/tank"),
        mount(2, "/tank/a"),
        mount(3, "/tank/a-b"),
        mount(4, "/tank"),
        mount(5, "/tank/a/x"),
    ];
    unmount_order(&mut mounts);
    let order: Vec<u64> = mounts.iter().map(|mount| mount.id).collect();
    assert_eq!(order, [3, 5, 2, 4, 1]);
}

#[test]
fn a_refusal_of_the_named_resource_comes_before_any_mount() {
    let _mounts = fake::install();
    let dir = truenas_ros::tempdir().unwrap();
    let beneath = dir.path().join("a");
    let mut model = Model::new(&[("tank", 1), ("tank/fs", 2), ("tank/fs/a", 3)], &[]);
    for (name, prop) in [
        ("tank/fs", ("canmount", n(0))),
        ("tank/fs/a", ("mountpoint", s(beneath.to_str().unwrap()))),
    ] {
        model.props.insert(name.to_owned(), listed(name, &[prop]));
    }
    let (zfs, model) = kernel(model);
    let Err(Error::ResourceRefused { resource, reason }) = zfs.mount_resource(&MountResourceArgs {
        resource: "tank/fs",
        recursive: true,
        ..MountResourceArgs::default()
    }) else {
        panic!("mounted");
    };
    assert_eq!((resource.as_str(), reason), ("tank/fs", ResourceRefusal::CanmountOff));
    assert!(!beneath.exists());
    assert!(state(&model).changes().is_empty());
}

fn mount(zfs: &Zfs, resource: &str) -> Vec<String> {
    let args = MountResourceArgs {
        resource,
        ..MountResourceArgs::default()
    };
    zfs.mount_resource(&args).unwrap()
}

#[test]
fn a_mounted_filesystem_is_left_as_it_is_whatever_refuses_its_mount_and_no_mount_point_is_made() {
    let mounts = fake::install();
    let dir = truenas_ros::tempdir().unwrap();
    let (gone, full) = (dir.path().join("gone"), dir.path().join("full"));
    std::fs::create_dir_all(full.join("x")).unwrap();
    let cases = [
        ("tank/elsewhere", vec![("mountpoint", s(gone.to_str().unwrap()))]),
        ("tank/off", vec![("canmount", n(0))]),
        (
            "tank/full",
            vec![("mountpoint", s(full.to_str().unwrap())), ("overlay", n(0))],
        ),
    ];
    let mut model = Model::new(
        &[("tank", 1), ("tank/elsewhere", 2), ("tank/off", 3), ("tank/full", 4)],
        &[],
    );
    for (superblock, (name, props)) in (1..).zip(&cases) {
        model.props.insert((*name).to_owned(), listed(name, props));
        mounts.get().name(superblock, name);
        mounts
            .get()
            .mount(superblock.into(), Some(superblock), MountAttr::empty());
    }
    let (zfs, _model) = kernel(model);
    for (name, _) in &cases {
        assert!(mount(&zfs, name).is_empty(), "{name}");
    }
    assert!(!gone.exists());
}

#[test]
fn a_filesystem_is_mounted_without_a_look_at_the_mount_table_or_after_one_when_another_namespace_mounts_it() {
    let mounts = fake::install();
    let dir = truenas_ros::tempdir().unwrap();
    let mut model = Model::new(&[("tank", 1), ("tank/a", 2), ("tank/b", 3)], &[]);
    for name in ["tank/a", "tank/b"] {
        let point = dir.path().join(&name[5..]);
        let props = [("mountpoint", s(point.to_str().unwrap()))];
        model.props.insert(name.to_owned(), listed(name, &props));
    }
    mounts.get().name(1, "tank/b");
    let (zfs, _model) = kernel(model);
    assert_eq!(mount(&zfs, "tank/a"), ["tank/a"]);
    assert_eq!(mounts.get().calls(), (0, 0));
    assert_eq!(mount(&zfs, "tank/b"), ["tank/b"]);
    assert!(dir.path().join("a").is_dir() && dir.path().join("b").is_dir());
}
