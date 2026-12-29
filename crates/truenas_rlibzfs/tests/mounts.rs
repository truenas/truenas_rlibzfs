// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

use truenas_rlibzfs::{Resource, WalkResourcesArgs, ZfsProp, ZfsPropSet};

mod common;

use common::{
    ExtraMount, Scratch, as_root, assert_tables, cli_table, create_filesystem, create_snapshots, live, ours, run,
};

#[test]
fn a_property_the_first_mount_contradicts_is_temporary_as_zfs_get_shows_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let fs = Scratch::create(&live, "temporary", &[]);
    let point = fs.mount_point().display().to_string();
    let snapshot = format!("{}@s", fs.0);
    create_snapshots(&live, &[&snapshot]);
    let mount_props = [
        ZfsProp::Mounted,
        ZfsProp::Atime,
        ZfsProp::Relatime,
        ZfsProp::Devices,
        ZfsProp::Exec,
        ZfsProp::Readonly,
        ZfsProp::Setuid,
        ZfsProp::Xattr,
        ZfsProp::Nbmand,
    ];
    let names = |props: &[ZfsProp]| props.iter().map(|prop| prop.name()).collect::<Vec<_>>().join(",");
    let check = |stage: &str| {
        eprintln!("stage: {stage}");
        let mut cli = cli_table(&["get", "-Hp", &names(&mount_props), &fs.0]);
        cli.extend(cli_table(&[
            "get",
            "-Hp",
            "devices,exec,setuid,xattr,nbmand",
            &snapshot,
        ]));
        let resources: Vec<Resource> = live
            .zfs
            .walk_resources(&WalkResourcesArgs {
                root: &fs.0,
                props: ZfsPropSet::of(&mount_props),
                snapshots: true,
                ..WalkResourcesArgs::default()
            })
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_tables(&ours(&resources, |_| true, false), &cli);
    };
    let remount = |options: &[&str]| {
        run("zfs", &["unmount", &fs.0]);
        run("zfs", &[&["mount"], options, &[fs.0.as_str()]].concat());
    };
    check("mounted as its properties say");
    remount(&["-o", "ro,noatime,nodev,noexec,nosuid,noxattr"]);
    check("mounted with each option against its default");
    run("zfs", &["unmount", &fs.0]);
    for prop in [
        "atime=off",
        "relatime=off",
        "devices=off",
        "exec=off",
        "readonly=on",
        "setuid=off",
        "xattr=off",
        "nbmand=on",
    ] {
        run("zfs", &["set", prop, &fs.0]);
    }
    run("zfs", &["mount", &fs.0]);
    check("mounted as properties against their defaults say");
    remount(&["-o", "rw,atime,relatime,dev,exec,suid,xattr,nomand"]);
    check("mounted with each option against its property");
    run("zfs", &["inherit", "atime", &fs.0]);
    remount(&[]);
    check("mounted with strictatime");
    run("zfs", &["unmount", &fs.0]);
    for prop in ["relatime", "devices", "exec", "readonly", "setuid", "xattr", "nbmand"] {
        run("zfs", &["inherit", prop, &fs.0]);
    }
    run("zfs", &["mount", &fs.0]);
    {
        let bind = ExtraMount::new(&["--bind", &point]);
        run("mount", &["-o", "remount,bind,ro", &bind.0]);
        check("a read-only bind mount after the filesystem's own");
        run("umount", &[point.as_str()]);
        check("only the read-only bind mount");
    }
    run("zfs", &["mount", "-o", "ro", &fs.0]);
    run("mount", &["-o", "remount,bind,rw", &point]);
    check("a read-only superblock under a read-write mount");
    let _snapshot_mount = ExtraMount::new(&["-t", "zfs", "-o", "nodev,noexec,nosuid,noxattr", &snapshot]);
    check("a snapshot mounted with each option against its default");
}

#[test]
fn a_walk_reads_each_filesystem_s_mount_as_it_is_when_the_walk_returns_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let root = Scratch::create(&live, "walk-view", &["canmount=noauto"]);
    let [a, b, c] = ["a", "b", "c"].map(|child| format!("{}/{child}", root.0));
    for child in [&a, &b, &c] {
        create_filesystem(&live, child, &[], true);
    }
    let props = "mounted,readonly";
    let mut walk = live
        .zfs
        .walk_resources(&WalkResourcesArgs {
            root: &root.0,
            props: ZfsPropSet::of(&[ZfsProp::Mounted, ZfsProp::Readonly]),
            ..WalkResourcesArgs::default()
        })
        .unwrap();
    let first = walk.next().unwrap().unwrap();
    assert_tables(
        &ours(&[first], |_| true, false),
        &cli_table(&["get", "-Hp", props, &root.0]),
    );
    let point = run("zfs", &["get", "-H", "-o", "value", "mountpoint", &a]);
    run("mount", &["-o", "remount,bind,ro", point.trim()]);
    run("zfs", &["unmount", &b]);
    let rest: Vec<Resource> = walk.map(Result::unwrap).collect();
    assert_tables(
        &ours(&rest, |_| true, false),
        &cli_table(&["get", "-Hp", props, &a, &b, &c]),
    );
}
