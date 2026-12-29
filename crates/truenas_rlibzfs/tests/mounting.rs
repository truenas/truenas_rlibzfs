// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{Scratch, as_root, as_user, create_filesystem, create_snapshots, live, run};
use truenas_rlibzfs::{
    CloneSnapshotArgs, CreateResourceArgs, CreateSnapshotsArgs, DestroyResourceArgs, Errno, Error,
    InheritResourcePropertyArgs, InheritSource, KeyFormat, MountOptions, MountResourceArgs, MountXattr, NewEncryption,
    NewKeySource, NewResource, NewSnapshots, ResourceRefusal, SetResourcePropertiesArgs, UnmountResourceArgs,
};
use truenas_ros::mount::{LSMT_ROOT, MountAttr, SbFlags, StatmountMask, iter_mount};

const ELOOP: i32 = 40;

fn mounts_of(source: &str) -> Vec<(String, MountAttr, SbFlags, Vec<String>)> {
    let mask = StatmountMask::MNT_BASIC
        | StatmountMask::SB_BASIC
        | StatmountMask::FS_TYPE
        | StatmountMask::SB_SOURCE
        | StatmountMask::MNT_POINT
        | StatmountMask::OPT_ARRAY;
    iter_mount(LSMT_ROOT, false, mask)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|mount| mount.fs_type.as_deref() == Some("zfs") && mount.sb_source.as_deref() == Some(source))
        .map(|mount| {
            (
                mount.mnt_point.unwrap().display().to_string(),
                mount.mnt_attr.unwrap(),
                mount.sb_flags.unwrap(),
                mount.opt_array.unwrap_or_default(),
            )
        })
        .collect()
}

fn mounted(resource: &str) -> bool {
    !mounts_of(resource).is_empty()
}

fn get(prop: &str, resource: &str) -> String {
    run("zfs", &["get", "-H", "-o", "value,source", prop, resource])
        .trim()
        .to_owned()
}

struct Place(String);

impl Drop for Place {
    fn drop(&mut self) {
        let mut points: Vec<String> = iter_mount(LSMT_ROOT, false, StatmountMask::MNT_POINT)
            .unwrap()
            .filter_map(Result::ok)
            .filter_map(|mount| mount.mnt_point.map(|point| point.display().to_string()))
            .filter(|point| point == &self.0 || point.starts_with(&format!("{}/", self.0)))
            .collect();
        points.sort_by(|a, b| b.cmp(a));
        for point in points {
            let _ = Command::new("umount").arg(&point).output();
        }
        let _ = std::fs::remove_dir_all(&self.0).or_else(|_| std::fs::remove_file(&self.0));
    }
}

#[test]
fn a_filesystem_mounted_here_has_the_flags_and_options_zfs_mount_gives_its_twin_and_unmounted_here_is_gone() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-twins", &[]);
    let cases: [(&[&str], MountOptions, &[&str]); 4] = [
        (&[], MountOptions::default(), &[]),
        (
            &[
                "atime=off",
                "exec=off",
                "setuid=off",
                "devices=off",
                "readonly=on",
                "xattr=dir",
            ],
            MountOptions::default(),
            &[],
        ),
        (&["relatime=off", "nbmand=on"], MountOptions::default(), &[]),
        (
            &["atime=on", "exec=on", "readonly=off", "xattr=sa"],
            MountOptions {
                atime: Some(false),
                exec: Some(false),
                readonly: Some(true),
                setuid: Some(false),
                devices: Some(false),
                xattr: Some(MountXattr::Off),
                ..MountOptions::default()
            },
            &["-o", "noatime,noexec,ro,nosuid,nodev,noxattr"],
        ),
    ];
    for (at, (props, options, cli_options)) in cases.into_iter().enumerate() {
        let ours = format!("{}/ours{at}", scratch.0);
        create_filesystem(&live, &ours, props, false);
        let cli = format!("{}/cli{at}", scratch.0);
        let mut args = vec!["create", "-u"];
        for prop in props {
            args.extend(["-o", prop]);
        }
        args.push(&cli);
        run("zfs", &args);
        let mounted_here = live
            .zfs
            .mount_resource(&MountResourceArgs {
                resource: &ours,
                options,
                ..MountResourceArgs::default()
            })
            .unwrap();
        assert_eq!(mounted_here, std::slice::from_ref(&ours));
        run("zfs", &[&["mount"], cli_options, &[cli.as_str()]].concat());
        let strip = |mounts: Vec<(String, MountAttr, SbFlags, Vec<String>)>| -> Vec<_> {
            mounts
                .into_iter()
                .map(|(_, attr, sb, options)| (attr, sb, options))
                .collect()
        };
        assert_eq!(strip(mounts_of(&ours)), strip(mounts_of(&cli)), "case {at}: {props:?}");
        for prop in [
            "atime", "relatime", "exec", "setuid", "devices", "readonly", "xattr", "nbmand",
        ] {
            assert_eq!(get(prop, &ours), get(prop, &cli), "case {at}: {prop}");
        }
        let unmounted = live
            .zfs
            .unmount_resource(&UnmountResourceArgs {
                resource: &ours,
                ..UnmountResourceArgs::default()
            })
            .unwrap();
        assert_eq!(unmounted, std::slice::from_ref(&ours));
        assert!(!mounted(&ours));
        assert_eq!(get("mounted", &ours), "no\t-");
        assert!(
            live.zfs
                .unmount_resource(&UnmountResourceArgs {
                    resource: &ours,
                    ..UnmountResourceArgs::default()
                })
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn a_tree_mounted_here_recursively_mounts_what_zfs_mount_a_would_and_unmounted_recursively_leaves_legacy() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-tree", &[]);
    let top = format!("{}/top", scratch.0);
    let legacy_point = Place(format!("/var/tmp/{}-mount-legacy", live.pool));
    for (child, props) in [
        ("", &[][..]),
        ("/a", &[]),
        ("/a/x", &[]),
        ("/b", &["canmount=noauto"]),
        ("/c", &["mountpoint=legacy"]),
        ("/d", &["mountpoint=none"]),
        ("/e", &["canmount=off"]),
        ("/f", &["canmount=off"]),
        ("/f/g", &[]),
    ] {
        create_filesystem(&live, &format!("{top}{child}"), props, false);
    }
    let mounted_here = live
        .zfs
        .mount_resource(&MountResourceArgs {
            resource: &top,
            recursive: true,
            ..MountResourceArgs::default()
        })
        .unwrap();
    let expected: Vec<String> = ["", "/a", "/a/x", "/f/g"]
        .iter()
        .map(|child| format!("{top}{child}"))
        .collect();
    assert_eq!(mounted_here, expected);
    for child in ["/b", "/c", "/d", "/e", "/f"] {
        assert!(!mounted(&format!("{top}{child}")), "{child}");
    }
    std::fs::create_dir_all(&legacy_point.0).unwrap();
    run("mount", &["-t", "zfs", &format!("{top}/c"), &legacy_point.0]);
    let unmounted = live
        .zfs
        .unmount_resource(&UnmountResourceArgs {
            resource: &top,
            recursive: true,
            ..UnmountResourceArgs::default()
        })
        .unwrap();
    assert_eq!(
        unmounted,
        ["/f/g", "/a/x", "/a", ""].map(|child| format!("{top}{child}"))
    );
    for name in &expected {
        assert!(!mounted(name), "{name}");
    }
    assert!(mounted(&format!("{top}/c")));
}

#[test]
fn a_mount_point_is_made_without_following_a_symlink_and_overlay_off_needs_an_empty_directory_as_zfs_mount_does() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-points", &[]);
    let altroot = run("zpool", &["get", "-H", "-o", "value", "altroot", &live.pool])
        .trim()
        .to_owned();
    let altroot = if altroot == "-" { String::new() } else { altroot };
    let within = format!("/{}-mount-points", live.pool);
    let base = Place(format!("{altroot}{within}"));
    std::fs::create_dir_all(format!("{}/real", base.0)).unwrap();
    std::os::unix::fs::symlink(format!("{}/real", base.0), format!("{}/link", base.0)).unwrap();
    let fs = |name: &str, props: &[&str]| {
        let name = format!("{}/{name}", scratch.0);
        create_filesystem(&live, &name, props, false);
        name
    };
    let mount = |resource: &str| {
        live.zfs.mount_resource(&MountResourceArgs {
            resource,
            ..MountResourceArgs::default()
        })
    };
    let deep = fs("deep", &[&format!("mountpoint={within}/new/deeper")]);
    mount(&deep).unwrap();
    let made = std::fs::metadata(format!("{}/new", base.0)).unwrap();
    assert_eq!(
        std::os::unix::fs::PermissionsExt::mode(&made.permissions()) & 0o7777,
        0o755
    );
    assert_eq!(mounts_of(&deep)[0].0, format!("{}/new/deeper", base.0));
    let linked = fs("linked", &[&format!("mountpoint={within}/link/fs")]);
    let Err(Error::Mount { source, .. }) = mount(&linked) else {
        panic!("mounted through a symlink");
    };
    assert_eq!(source.raw_os_error(), Some(ELOOP));
    assert!(!Path::new(&format!("{}/real/fs", base.0)).exists());
    let tmpfs = Place(format!("{}/tmpfs", base.0));
    std::fs::create_dir_all(&tmpfs.0).unwrap();
    run("mount", &["-t", "tmpfs", "tmpfs", &tmpfs.0]);
    let on_zfs = format!("{}/full", scratch.mount_point().display());
    for (mountpoint, dir) in [
        (None, on_zfs),
        (Some(format!("{within}/tmpfs/full")), format!("{}/full", tmpfs.0)),
    ] {
        let full = format!("{}/full", scratch.0);
        let _ = live.zfs.destroy_resource(&DestroyResourceArgs {
            resource: &full,
            ..DestroyResourceArgs::default()
        });
        let mut props = vec!["overlay=off".to_owned()];
        props.extend(mountpoint.map(|mountpoint| format!("mountpoint={mountpoint}")));
        let full = fs("full", &props.iter().map(String::as_str).collect::<Vec<_>>());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/file"), b"x").unwrap();
        let Err(Error::ResourceRefused { reason, .. }) = mount(&full) else {
            panic!("mounted on {dir}");
        };
        assert_eq!(reason, ResourceRefusal::NotEmpty(dir.clone()));
        let cli = Command::new("zfs").args(["mount", &full]).output().unwrap();
        assert!(!cli.status.success(), "zfs mount {full} on {dir}");
        std::fs::remove_file(format!("{dir}/file")).unwrap();
        mount(&full).unwrap();
        assert_eq!(mounts_of(&full)[0].0, dir);
        live.zfs
            .unmount_resource(&UnmountResourceArgs {
                resource: &full,
                ..UnmountResourceArgs::default()
            })
            .unwrap();
    }
}

#[test]
fn a_filesystem_mounted_elsewhere_than_its_mountpoint_is_left_there_alone_and_no_mount_point_is_made() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-elsewhere", &[]);
    let elsewhere = format!("{}/fs", scratch.0);
    create_filesystem(&live, &elsewhere, &[], false);
    let place = Place(format!("/var/tmp/{}-mount-elsewhere", live.pool));
    let mount = |mount_point| {
        live.zfs
            .mount_resource(&MountResourceArgs {
                resource: &elsewhere,
                mount_point,
                ..MountResourceArgs::default()
            })
            .unwrap()
    };
    assert_eq!(mount(Some(&place.0)), std::slice::from_ref(&elsewhere));
    assert!(mount(None).is_empty());
    let points: Vec<String> = mounts_of(&elsewhere).into_iter().map(|(point, ..)| point).collect();
    assert_eq!(points, std::slice::from_ref(&place.0));
    assert!(!scratch.mount_point().join("fs").exists());
}

#[test]
fn a_snapshot_mounted_at_a_mount_point_here_is_unmounted_by_that_mount_point_alone() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-snapshot", &[]);
    let snapshot = format!("{}@s", scratch.0);
    create_snapshots(&live, &[&snapshot]);
    let place = Place(format!("/var/tmp/{}-mount-snapshot", live.pool));
    let mounted_here = live
        .zfs
        .mount_resource(&MountResourceArgs {
            resource: &snapshot,
            mount_point: Some(&place.0),
            ..MountResourceArgs::default()
        })
        .unwrap();
    assert_eq!(mounted_here, std::slice::from_ref(&snapshot));
    let mounts = mounts_of(&snapshot);
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0].0, place.0);
    let unmount = |mount_point| {
        live.zfs.unmount_resource(&UnmountResourceArgs {
            resource: &snapshot,
            mount_point: Some(mount_point),
            ..UnmountResourceArgs::default()
        })
    };
    let elsewhere = scratch.mount_point().display().to_string();
    let Err(Error::ResourceRefused { reason, .. }) = unmount(&elsewhere) else {
        panic!("unmounted at {elsewhere}");
    };
    assert_eq!(reason, ResourceRefusal::NotMountedAt(elsewhere.clone()));
    assert!(mounted(&scratch.0));
    assert_eq!(unmount(&place.0).unwrap(), std::slice::from_ref(&snapshot));
    assert!(!mounted(&snapshot));
}

#[test]
fn an_unmount_is_not_refused_as_busy_when_other_threads_start_processes_that_get_copies_of_its_descriptors() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "unmount-spawn", &[]);
    let place = Place(format!("/var/tmp/{}-unmount-spawn", live.pool));
    let bind = "for i in $(seq 100); do mkdir -p \"$1/$i\" && mount --bind \"$0\" \"$1/$i\" || exit 1; done";
    run(
        "sh",
        &["-c", bind, &scratch.mount_point().display().to_string(), &place.0],
    );
    let done = AtomicBool::new(false);
    let unmounted = std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    run("true", &[]);
                }
            });
        }
        let unmounted = live.zfs.unmount_resource(&UnmountResourceArgs {
            resource: &scratch.0,
            ..UnmountResourceArgs::default()
        });
        done.store(true, Ordering::Relaxed);
        unmounted
    });
    assert_eq!(unmounted.unwrap(), std::slice::from_ref(&scratch.0));
    assert!(!mounted(&scratch.0));
}

#[test]
fn an_encryption_roots_key_is_loaded_by_a_mount_only_when_asked_and_unloaded_by_an_unmount_only_when_asked() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-keys", &[]);
    let key = Place(format!("/var/tmp/{}-mount-key", live.pool));
    std::fs::write(&key.0, b"mount key phrase\n").unwrap();
    let root = format!("{}/root", scratch.0);
    let location = format!("file://{}", key.0);
    let mut args = CreateResourceArgs::new(&root, NewResource::Filesystem);
    args.encryption = Some(NewEncryption::new(
        KeyFormat::Passphrase,
        NewKeySource::Location(&location),
    ));
    live.zfs.create_resource(&args).unwrap();
    create_filesystem(&live, &format!("{root}/child"), &[], false);
    run("zfs", &["unload-key", &root]);
    let mount = |load_key| {
        live.zfs.mount_resource(&MountResourceArgs {
            resource: &root,
            load_key,
            recursive: true,
            ..MountResourceArgs::default()
        })
    };
    let Err(Error::ResourceRefused { reason, .. }) = mount(false) else {
        panic!("mounted without its key");
    };
    assert_eq!(reason, ResourceRefusal::KeyNotLoaded);
    assert_eq!(get("keystatus", &root), "unavailable\t-");
    assert_eq!(mount(true).unwrap(), [root.clone(), format!("{root}/child")]);
    let unmount = |unload_key| {
        live.zfs.unmount_resource(&UnmountResourceArgs {
            resource: &root,
            recursive: true,
            unload_key,
            ..UnmountResourceArgs::default()
        })
    };
    unmount(false).unwrap();
    assert_eq!(get("keystatus", &root), "available\t-");
    mount(false).unwrap();
    unmount(true).unwrap();
    assert_eq!(get("keystatus", &root), "unavailable\t-");
    assert!(!mounted(&root) && !mounted(&format!("{root}/child")));
}

#[test]
fn a_key_another_namespace_keeps_busy_leaves_what_was_unmounted_mounted_again_as_zfs_unmount_u_leaves_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "unload-busy", &[]);
    let key = Place(format!("/var/tmp/{}-unload-busy-key", live.pool));
    std::fs::write(&key.0, b"busy key phrase\n").unwrap();
    let root = format!("{}/root", scratch.0);
    let child = format!("{root}/child");
    let location = format!("file://{}", key.0);
    let mut args = CreateResourceArgs::new(&root, NewResource::Filesystem);
    args.encryption = Some(NewEncryption::new(
        KeyFormat::Passphrase,
        NewKeySource::Location(&location),
    ));
    args.mount = true;
    live.zfs.create_resource(&args).unwrap();
    create_filesystem(&live, &child, &[], true);
    // Other tests run meanwhile, and a copy of their mounts that outlived them would keep their filesystems busy.
    let mut holder = Command::new("unshare")
        .args([
            "--mount",
            "--propagation",
            "slave",
            "--",
            "sh",
            "-c",
            "mount --make-rprivate \"$0\" && echo ready && exec sleep 300",
        ])
        .arg(scratch.mount_point())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(holder.stdout.take().unwrap()), &mut ready).unwrap();
    assert_eq!(ready, "ready\n");
    let unmount = || {
        live.zfs.unmount_resource(&UnmountResourceArgs {
            resource: &root,
            recursive: true,
            unload_key: true,
            ..UnmountResourceArgs::default()
        })
    };
    let busy = unmount();
    let _ = holder.kill();
    let _ = holder.wait();
    assert_eq!(busy.unwrap_err().errno(), Some(Errno::EBUSY));
    assert!(mounted(&root) && mounted(&child));
    assert_eq!(get("keystatus", &root), "available\t-");
    unmount().unwrap();
    assert_eq!(get("keystatus", &root), "unavailable\t-");
}

#[test]
fn a_user_is_refused_a_mount_and_an_unmount_by_the_kernel_and_nothing_changes() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let noauto = format!("{}/props/a/b", live.pool);
    let dir = Place(run("mktemp", &["-d"]).trim().to_owned());
    let mounting = live.zfs.mount_resource(&MountResourceArgs {
        resource: &noauto,
        mount_point: Some(&dir.0),
        ..MountResourceArgs::default()
    });
    assert_eq!(
        mounting.as_ref().err().and_then(Error::errno),
        Some(Errno::EPERM),
        "{mounting:?}"
    );
    assert!(!mounted(&noauto));
    let top = live.pool.clone();
    let before = mounts_of(&top);
    assert!(!before.is_empty());
    let unmounting = live.zfs.unmount_resource(&UnmountResourceArgs {
        resource: &top,
        ..UnmountResourceArgs::default()
    });
    assert_eq!(
        unmounting.as_ref().err().and_then(Error::errno),
        Some(Errno::EPERM),
        "{unmounting:?}"
    );
    assert_eq!(mounts_of(&top), before);
}

fn tree_state(top: &str, side: &str, children: &[&str], gone: &str) -> Vec<String> {
    let mut state: Vec<String> = children
        .iter()
        .map(|child| {
            let name = format!("{top}{child}");
            let points: Vec<String> = mounts_of(&name).into_iter().map(|(point, ..)| point).collect();
            format!("{child}: {points:?} {}", get("mountpoint", &name))
        })
        .collect();
    state.push(format!("{gone} there: {}", Path::new(gone).exists()));
    state
        .into_iter()
        .map(|line| {
            line.replace(&format!("/{side}"), "/SIDE")
                .replace(&format!("-{side}"), "-SIDE")
        })
        .collect()
}

const TREE: [&str; 7] = ["", "/a", "/a/x", "/b", "/c", "/d", "/e"];

fn twin_tree(live: &common::Live, scratch: &str, side: &str) -> String {
    let top = format!("{scratch}/{side}");
    let own = format!("mountpoint=/{}-remount-own-{side}", live.pool);
    for (child, args) in [
        ("", &[][..]),
        ("/a", &[]),
        ("/a/x", &[]),
        ("/b", &["-o", own.as_str()]),
        ("/c", &["-o", "canmount=noauto"]),
        ("/d", &["-u"]),
        ("/e", &["-o", "canmount=off"]),
    ] {
        let name = format!("{top}{child}");
        if side == "cli" {
            run("zfs", &[&["create"], args, &[name.as_str()]].concat());
        } else {
            let props: Vec<&str> = args.iter().copied().filter(|arg| !arg.starts_with('-')).collect();
            create_filesystem(live, &name, &props, !args.contains(&"-u"));
        }
    }
    top
}

#[test]
fn a_change_of_mountpoint_or_canmount_moves_the_mounts_it_affects_as_zfs_set_and_zfs_inherit_move_them() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "remount", &[]);
    let base = scratch.mount_point().display().to_string();
    let altroot = base.strip_suffix(&format!("/{}", scratch.0)).unwrap_or("").to_owned();
    let _places = ["ours", "cli"].map(|side| Place(format!("{altroot}/{}-remount-new-{side}", live.pool)));
    let _owns = ["ours", "cli"].map(|side| Place(format!("{altroot}/{}-remount-own-{side}", live.pool)));
    let ours = twin_tree(&live, &scratch.0, "ours");
    let cli = twin_tree(&live, &scratch.0, "cli");
    let set = |prop: &str, value: &str, remount: bool| {
        let mut args = SetResourcePropertiesArgs::new(&ours);
        args.remount = remount;
        args.set(prop, value).unwrap();
        live.zfs.set_resource_properties(&args).unwrap();
    };
    let compare = |stage: &str| {
        let state = |top: &str, side: &str| tree_state(top, side, &TREE, &format!("{base}/{side}"));
        assert_eq!(state(&ours, "ours"), state(&cli, "cli"), "{stage}");
    };
    compare("made");
    set("mountpoint", &format!("/{}-remount-new-ours", live.pool), true);
    run(
        "zfs",
        &["set", &format!("mountpoint=/{}-remount-new-cli", live.pool), &cli],
    );
    compare("a new mountpoint");
    assert!(mounted(&format!("{ours}/d")), "canmount=on at a new mountpoint");
    set("canmount", "off", true);
    run("zfs", &["set", "canmount=off", &cli]);
    compare("canmount=off");
    live.zfs
        .inherit_resource_property(&InheritResourcePropertyArgs {
            resource: &ours,
            property: "mountpoint",
            source: InheritSource::Parent,
        })
        .unwrap();
    run("zfs", &["inherit", "mountpoint", &cli]);
    compare("the mountpoint inherited");
    set("canmount", "on", true);
    run("zfs", &["set", "canmount=on", &cli]);
    compare("canmount=on");
    run("zfs", &["mount", &ours]);
    run("zfs", &["mount", &cli]);
    set("mountpoint", &format!("/{}-remount-new-ours", live.pool), false);
    run(
        "zfs",
        &["set", "-u", &format!("mountpoint=/{}-remount-new-cli", live.pool), &cli],
    );
    compare("a new mountpoint without remount");
}

#[test]
fn a_mount_that_cannot_be_unmounted_for_a_new_mountpoint_leaves_the_property_and_every_mount_as_they_were() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "remount-busy", &[]);
    let base = scratch.mount_point().display().to_string();
    let ours = twin_tree(&live, &scratch.0, "ours");
    let cli = twin_tree(&live, &scratch.0, "cli");
    let state = |top: &str, side: &str| tree_state(top, side, &TREE, &format!("{base}/{side}"));
    let before = state(&ours, "ours");
    let held = ["ours", "cli"].map(|side| std::fs::File::create(format!("{base}/{side}/held")).unwrap());
    let mut args = SetResourcePropertiesArgs::new(&ours);
    args.set("mountpoint", "/elsewhere").unwrap();
    let Err(Error::Unmount { resource, source, .. }) = live.zfs.set_resource_properties(&args) else {
        panic!("set with a busy mount");
    };
    assert_eq!(
        (resource.as_str(), source.raw_os_error()),
        (ours.as_str(), Some(Errno::EBUSY.0))
    );
    let refused = Command::new("zfs")
        .args(["set", "mountpoint=/elsewhere", &cli])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert_eq!(state(&ours, "ours"), before);
    let mut cli_after = state(&cli, "cli");
    assert!(
        mounted(&format!("{cli}/d")),
        "zfs set mounts canmount=on that was not mounted"
    );
    let d = TREE.iter().position(|child| *child == "/d").unwrap();
    cli_after[d].clone_from(&before[d]);
    assert_eq!(cli_after, before);
    drop(held);
}

#[test]
fn a_user_is_refused_the_unmount_a_new_mountpoint_needs_and_nothing_is_set() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let fs = format!("{}/order", live.pool);
    let before = (mounts_of(&fs), get("mountpoint", &fs));
    assert!(!before.0.is_empty());
    let mut args = SetResourcePropertiesArgs::new(&fs);
    args.set("mountpoint", "/elsewhere").unwrap();
    let result = live.zfs.set_resource_properties(&args);
    assert!(matches!(result, Err(Error::Unmount { .. })), "{result:?}");
    assert_eq!(result.err().and_then(|e| e.errno()), Some(Errno::EPERM));
    assert_eq!((mounts_of(&fs), get("mountpoint", &fs)), before);
}

#[test]
fn a_filesystem_created_or_cloned_here_with_mount_is_mounted_as_zfs_create_and_zfs_clone_mount_their_twins() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-new", &[]);
    let shown = |name: &str, side: &str| -> Vec<(String, MountAttr, SbFlags, Vec<String>)> {
        mounts_of(name)
            .into_iter()
            .map(|(point, attr, sb, options)| (point.replace(side, "side"), attr, sb, options))
            .collect()
    };
    let cases: [&[&str]; 4] = [
        &[],
        &["atime=off", "exec=off", "readonly=on"],
        &["canmount=noauto"],
        &["mountpoint=legacy"],
    ];
    for (at, props) in cases.into_iter().enumerate() {
        let (ours, cli) = (format!("{}/ours{at}", scratch.0), format!("{}/cli{at}", scratch.0));
        let mut args = CreateResourceArgs::new(&ours, NewResource::Filesystem);
        args.mount = true;
        for prop in props {
            let (prop, value) = prop.split_once('=').unwrap();
            args.set(prop, value).unwrap();
        }
        live.zfs.create_resource(&args).unwrap();
        let mut cli_args = vec!["create"];
        for prop in props {
            cli_args.extend(["-o", prop]);
        }
        cli_args.push(&cli);
        run("zfs", &cli_args);
        assert_eq!(shown(&ours, "ours"), shown(&cli, "cli"), "{props:?}");
        assert_eq!(mounted(&ours), at < 2, "{props:?}");
    }
    let origin = format!("{}/ours1@s", scratch.0);
    live.zfs
        .create_snapshots(&CreateSnapshotsArgs {
            snapshots: NewSnapshots::Named(&[&origin]),
            user_props: &[],
        })
        .unwrap();
    let (ours, cli) = (format!("{}/ours-clone", scratch.0), format!("{}/cli-clone", scratch.0));
    let mut args = CloneSnapshotArgs::new(&origin, &ours);
    args.mount = true;
    live.zfs.clone_snapshot(&args).unwrap();
    run("zfs", &["clone", &origin, &cli]);
    assert_eq!(shown(&ours, "ours"), shown(&cli, "cli"));
    assert!(mounted(&ours));
}

#[test]
fn a_mount_point_too_long_for_fsconfig_is_mounted_as_zfs_mount_mounts_its_twin_and_its_snapshots_automount() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-long", &[]);
    let base = scratch.mount_point().display().to_string();
    let long = "l".repeat(256 - base.len() - "/ours/".len());
    let mut seen = Vec::new();
    for side in ["ours", "cli"] {
        let name = format!("{}/{side}/{long}", scratch.0);
        let mut args = CreateResourceArgs::new(&name, NewResource::Filesystem);
        args.parents = true;
        live.zfs.create_resource(&args).unwrap();
        let snapshot = format!("{name}@s");
        live.zfs
            .create_snapshots(&CreateSnapshotsArgs {
                snapshots: NewSnapshots::Named(&[&snapshot]),
                user_props: &[],
            })
            .unwrap();
        match side {
            "ours" => drop(
                live.zfs
                    .mount_resource(&MountResourceArgs {
                        resource: &name,
                        ..MountResourceArgs::default()
                    })
                    .unwrap(),
            ),
            _ => drop(run("zfs", &["mount", &name])),
        }
        let mounts = mounts_of(&name);
        let point = &mounts[0].0;
        assert_eq!(point.len(), if side == "ours" { 256 } else { 255 }, "{side}");
        std::fs::read_dir(format!("{point}/.zfs/snapshot/s")).unwrap();
        assert_eq!(mounts_of(&snapshot).len(), 1, "{side}");
        seen.push(
            mounts
                .into_iter()
                .map(|(point, attr, sb, options)| (point.replace(side, "side"), attr, sb, options))
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(seen[0], seen[1]);
}

#[test]
fn a_filesystem_created_here_that_cannot_be_mounted_is_left_created_with_not_mounted_as_zfs_create_leaves_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "mount-new-refused", &[]);
    let base = scratch.mount_point().display().to_string();
    for side in ["ours", "cli"] {
        let point = format!("{base}/{side}-full");
        std::fs::create_dir_all(&point).unwrap();
        std::fs::write(format!("{point}/f"), b"").unwrap();
        let name = format!("{}/{side}", scratch.0);
        match side {
            "ours" => {
                let mut args = CreateResourceArgs::new(&name, NewResource::Filesystem);
                args.mount = true;
                args.set("mountpoint", format!("/{}/{side}-full", scratch.0).as_str())
                    .unwrap();
                args.set("overlay", "off").unwrap();
                let e = live.zfs.create_resource(&args).unwrap_err();
                assert!(
                    matches!(&e, Error::NotMounted { resource, .. } if *resource == name),
                    "{e:?}"
                );
            }
            _ => {
                let mountpoint = format!("mountpoint=/{}/{side}-full", scratch.0);
                let args = ["create", "-o", &mountpoint, "-o", "overlay=off", &name];
                let out = Command::new("zfs").args(args).output().unwrap();
                let warned = String::from_utf8_lossy(&out.stderr).contains("successfully created, but not mounted");
                assert!(warned, "{out:?}");
            }
        }
        assert_eq!(run("zfs", &["list", "-H", "-o", "name", &name]).trim(), name);
        assert!(!mounted(&name), "{side}");
    }
}
