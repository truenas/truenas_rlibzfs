// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::path::Path;
use std::process::Command;

use common::{Live, Scratch, as_root, as_user, create_filesystem, live, run, tree_names as names, zfs_mounts};
use truenas_rlibzfs::{
    CreateResourceArgs, CreateSnapshotsArgs, Errno, Error, MountResourceArgs, NewResource, NewSnapshots,
    RenameResourceArgs,
};
use truenas_ros::mount::StatmountMask;

fn mounts(top: &str) -> Vec<(String, String, u64)> {
    let mut found: Vec<(String, String, u64)> = zfs_mounts(top, StatmountMask::MNT_BASIC | StatmountMask::MNT_POINT)
        .into_iter()
        .map(|mount| {
            (
                mount.sb_source.unwrap(),
                mount.mnt_point.unwrap().display().to_string(),
                mount.mnt_id.unwrap(),
            )
        })
        .collect();
    found.sort();
    found
}

fn shown(top: &str, side: &str) -> (Vec<String>, Vec<(String, String)>) {
    let names = names(top).iter().map(|name| name.replace(side, "side")).collect();
    let mounts = mounts(top)
        .into_iter()
        .map(|(source, point, _)| (source.replace(side, "side"), point.replace(side, "side")))
        .collect();
    (names, mounts)
}

fn tree(live: &Live, scratch: &str, side: &str, base: &str) -> String {
    let top = format!("{scratch}/{side}");
    create_filesystem(live, &top, &[], true);
    create_filesystem(live, &format!("{top}/a"), &[], true);
    create_filesystem(
        live,
        &format!("{top}/own"),
        &[&format!("mountpoint=/{scratch}/{side}-own")],
        true,
    );
    create_filesystem(live, &format!("{top}/a/noauto"), &["canmount=noauto"], true);
    let volume_name = format!("{top}/v");
    let mut volume = CreateResourceArgs::new(&volume_name, NewResource::Volume { size: 16 << 20 });
    volume.mount = true;
    live.zfs.create_resource(&volume).unwrap();
    let snapshot = format!("{top}/a@s");
    live.zfs
        .create_snapshots(&CreateSnapshotsArgs {
            snapshots: NewSnapshots::Named(&[&snapshot]),
            user_props: &[],
        })
        .unwrap();
    live.zfs
        .mount_resource(&MountResourceArgs {
            resource: &snapshot,
            mount_point: Some(&format!("{base}/{side}-snapshot")),
            ..MountResourceArgs::default()
        })
        .unwrap();
    top
}

const ENAMETOOLONG: i32 = 36;

fn rename<'a>(from: &'a str, to: &'a str) -> RenameResourceArgs<'a> {
    RenameResourceArgs {
        resource: from,
        to,
        ..RenameResourceArgs::default()
    }
}

#[test]
fn a_mounted_tree_renamed_here_moves_its_mounts_and_old_mount_points_as_zfs_rename_moves_its_twins() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "rename-tree", &[]);
    let base = scratch.mount_point().display().to_string();
    let mut seen = Vec::new();
    for side in ["ours", "cli"] {
        let top = tree(&live, &scratch.0, side, &base);
        let moved = format!("{}/{side}-moved", scratch.0);
        match side {
            "ours" => live.zfs.rename_resource(&rename(&top, &moved)).unwrap(),
            _ => drop(run("zfs", &["rename", &top, &moved])),
        }
        let old = [format!("{base}/{side}"), format!("{base}/{side}/a")];
        seen.push((shown(&moved, side), old.map(|point| Path::new(&point).exists())));
    }
    assert_eq!(seen[0], seen[1]);
    let ((_, mounts), _) = &seen[0];
    assert!(mounts.contains(&(format!("{}/side-moved/a", scratch.0), format!("{base}/side-moved/a"))));
}

#[test]
fn a_tree_renamed_here_without_unmounting_keeps_each_mount_where_it_is_as_zfs_rename_u_keeps_its_twins() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "rename-left", &[]);
    let base = scratch.mount_point().display().to_string();
    let mut seen = Vec::new();
    for side in ["ours", "cli"] {
        let top = tree(&live, &scratch.0, side, &base);
        let ids: Vec<u64> = mounts(&top).into_iter().map(|(.., id)| id).collect();
        let moved = format!("{}/{side}-moved", scratch.0);
        match side {
            "ours" => live
                .zfs
                .rename_resource(&RenameResourceArgs {
                    no_unmount: true,
                    ..rename(&top, &moved)
                })
                .unwrap(),
            _ => drop(run("zfs", &["rename", "-u", &top, &moved])),
        }
        let kept: Vec<u64> = mounts(&moved).into_iter().map(|(.., id)| id).collect();
        assert_eq!(kept, ids, "{side}");
        seen.push(shown(&moved, side));
    }
    assert_eq!(seen[0], seen[1]);
}

#[test]
fn a_tree_whose_mountpoint_is_legacy_is_renamed_here_with_the_mounts_beneath_it_left_as_zfs_rename_leaves_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "rename-legacy", &[]);
    let mut seen = Vec::new();
    for side in ["ours", "cli"] {
        let top = format!("{}/{side}", scratch.0);
        create_filesystem(&live, &top, &["mountpoint=legacy"], true);
        let own = format!("mountpoint=/{}/{side}-own", scratch.0);
        create_filesystem(&live, &format!("{top}/own"), &[&own], true);
        let ids: Vec<u64> = mounts(&top).into_iter().map(|(.., id)| id).collect();
        assert_eq!(ids.len(), 1, "{side}");
        let moved = format!("{}/{side}-moved", scratch.0);
        match side {
            "ours" => live.zfs.rename_resource(&rename(&top, &moved)).unwrap(),
            _ => drop(run("zfs", &["rename", &top, &moved])),
        }
        let kept: Vec<u64> = mounts(&moved).into_iter().map(|(.., id)| id).collect();
        assert_eq!(kept, ids, "{side}");
        seen.push(shown(&moved, side));
    }
    assert_eq!(seen[0], seen[1]);
}

#[test]
fn a_rename_here_with_parents_creates_and_mounts_the_missing_ancestors_as_zfs_rename_p_does_for_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "rename-parents", &[]);
    let base = scratch.mount_point().display().to_string();
    let mut seen = Vec::new();
    for side in ["ours", "cli"] {
        let top = tree(&live, &scratch.0, side, &base);
        let moved = format!("{}/{side}-new/deeper/moved", scratch.0);
        match side {
            "ours" => live
                .zfs
                .rename_resource(&RenameResourceArgs {
                    parents: true,
                    ..rename(&top, &moved)
                })
                .unwrap(),
            _ => drop(run("zfs", &["rename", "-p", &top, &moved])),
        }
        seen.push(shown(&format!("{}/{side}-new", scratch.0), side));
    }
    assert_eq!(seen[0], seen[1]);
    let (_, mounts) = &seen[0];
    let ancestor = format!("{}/side-new/deeper", scratch.0);
    assert!(mounts.iter().any(|(source, _)| *source == ancestor), "{mounts:?}");
}

#[test]
fn a_busy_mount_leaves_the_tree_unrenamed_and_mounted_again_as_zfs_rename_leaves_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "rename-busy", &[]);
    let base = scratch.mount_point().display().to_string();
    let mut seen = Vec::new();
    for side in ["ours", "cli"] {
        let top = tree(&live, &scratch.0, side, &base);
        let busy = std::fs::File::create(format!("{base}/{side}/busy")).unwrap();
        let moved = format!("{}/{side}-moved", scratch.0);
        match side {
            "ours" => {
                let e = live.zfs.rename_resource(&rename(&top, &moved)).unwrap_err();
                assert!(matches!(e, Error::Unmount { .. }), "{e:?}");
                assert_eq!(e.errno(), Some(Errno::EBUSY));
            }
            _ => assert!(
                !Command::new("zfs")
                    .args(["rename", &top, &moved])
                    .status()
                    .unwrap()
                    .success()
            ),
        }
        drop(busy);
        assert!(names(&moved).is_empty(), "{side}");
        seen.push(shown(&top, side));
    }
    assert_eq!(seen[0], seen[1]);
    let (_, mounts) = &seen[0];
    assert!(mounts.contains(&(format!("{}/side/a", scratch.0), format!("{base}/side/a"))));
}

#[test]
fn a_rename_the_kernel_refuses_after_the_unmount_mounts_the_tree_again_as_zfs_rename_mounts_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "rename-refused", &[]);
    let mut seen = Vec::new();
    for side in ["ours", "cli"] {
        let top = format!("{}/{side}", scratch.0);
        create_filesystem(&live, &top, &[], true);
        let long = format!("{top}/{}", "l".repeat(200));
        create_filesystem(&live, &long, &[], true);
        let moved = format!("{top}{}", "x".repeat(40));
        match side {
            "ours" => {
                let e = live.zfs.rename_resource(&rename(&top, &moved)).unwrap_err();
                assert_eq!(e.errno(), Some(Errno(ENAMETOOLONG)), "{e:?}");
            }
            _ => assert!(
                !Command::new("zfs")
                    .args(["rename", &top, &moved])
                    .status()
                    .unwrap()
                    .success()
            ),
        }
        assert!(names(&moved).is_empty(), "{side}");
        seen.push(shown(&top, side));
    }
    assert_eq!(seen[0], seen[1]);
    let (_, mounts) = &seen[0];
    assert_eq!(mounts.len(), 2, "{mounts:?}");
}

#[test]
fn a_user_is_refused_a_rename_by_the_kernel_and_nothing_changes() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    for (resource, unmount) in [
        (format!("{}/fs/child", live.pool), true),
        (format!("{}/vol", live.pool), false),
        (format!("{}/props/a/b", live.pool), false),
    ] {
        let before = (names(&resource), mounts(&resource));
        let to = format!("{resource}-renamed");
        let e = live.zfs.rename_resource(&rename(&resource, &to)).unwrap_err();
        assert_eq!(e.errno(), Some(Errno::EPERM), "{resource}: {e:?}");
        assert_eq!(matches!(e, Error::Unmount { .. }), unmount, "{resource}: {e:?}");
        assert_eq!((names(&resource), mounts(&resource)), before, "{resource}");
        assert!(names(&to).is_empty(), "{resource}");
    }
}
