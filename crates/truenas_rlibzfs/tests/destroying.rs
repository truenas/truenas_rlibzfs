// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{
    Live, Scratch, as_root, as_user, create_filesystem, create_snapshots, create_volume, immutable, live, run,
    tree_names as names, zfs_mounts,
};
use truenas_nvpair::{NvList, NvValue};
use truenas_rlibzfs::{
    CloneSnapshotArgs, DestroyResourceArgs, DestroySnapshotsArgs, Errno, Error, HoldSnapshotsArgs, MountResourceArgs,
    ResourceRefusal, RollbackResourceArgs, Snapshots,
};
use truenas_ros::mount::StatmountMask;
use truenas_zfs_ioctl::{ChannelProgramArgs, DEFAULT_INSTRUCTION_LIMIT, DEFAULT_MEMORY_LIMIT};

const DESTROY_PROGRAM: &str = include_str!("../src/resource/destroy/program.lua");

fn mounts(top: &str) -> Vec<String> {
    let mut found: Vec<String> = zfs_mounts(top, StatmountMask::empty())
        .into_iter()
        .filter_map(|mount| mount.sb_source)
        .collect();
    found.sort();
    found
}

fn points_outside_zfs_snapshot(top: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = zfs_mounts(top, StatmountMask::MNT_POINT)
        .into_iter()
        .filter_map(|mount| mount.mnt_point)
        .filter(|point| !point.to_str().unwrap().contains("/.zfs/snapshot/"))
        .collect();
    found.sort();
    found
}

fn points_in_the_way(refused: Result<(), Error>) -> Vec<PathBuf> {
    match refused {
        Err(Error::ResourceRefused {
            reason: ResourceRefusal::Mounted(mut points),
            ..
        }) => {
            points.sort();
            points
        }
        other => panic!("{other:?}"),
    }
}

fn get(prop: &str, resource: &str) -> String {
    run("zfs", &["get", "-H", "-o", "value", prop, resource])
        .trim()
        .to_owned()
}

fn zfs_succeeds(args: &[&str]) -> bool {
    Command::new("zfs").args(args).output().unwrap().status.success()
}

fn filesystem(live: &Live, name: &str) {
    create_filesystem(live, name, &[], false);
}

fn snapshot(live: &Live, name: &str) {
    create_snapshots(live, &[name]);
}

fn mount(live: &Live, name: &str) {
    live.zfs
        .mount_resource(&MountResourceArgs {
            resource: name,
            recursive: true,
            ..MountResourceArgs::default()
        })
        .unwrap();
}

fn stream_source(live: &Live, name: &str) {
    filesystem(live, name);
    mount(live, name);
    let point = get("mountpoint", name);
    let mut random = std::fs::File::open("/dev/urandom").unwrap();
    for snap in ["1", "2"] {
        let mut data = vec![0; 2 << 20];
        random.read_exact(&mut data).unwrap();
        std::fs::write(format!("{point}/{snap}"), data).unwrap();
        snapshot(live, &format!("{name}@{snap}"));
    }
}

fn cut_receive(send: &str, recv: &str, target: &str) {
    let script = format!("zfs send {send} | head -c 262144 | zfs recv -s -u {recv} {target}");
    let _ = Command::new("sh").args(["-c", &script]).output().unwrap();
    assert_ne!(get("receive_resume_token", target), "-", "no receive state in {target}");
}

fn destroy_by_program(live: &Live, name: &str, guid: u64) {
    let mut arg = NvList::new();
    arg.push_string_array("names", &[name]).unwrap();
    arg.push("guids", NvValue::Uint64Array(vec![guid])).unwrap();
    arg.push("defer", NvValue::BooleanValue(false)).unwrap();
    let out = live
        .zfs
        .device()
        .channel_program(&ChannelProgramArgs {
            pool: &live.pool,
            program: DESTROY_PROGRAM,
            arg: &arg,
            sync: true,
            instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
            memory_limit: DEFAULT_MEMORY_LIMIT,
        })
        .unwrap();
    assert!(
        matches!(out.get("return"), Some(NvValue::Nvlist(failed)) if failed.is_empty()),
        "{out:?}"
    );
}

fn recursive(resource: &str) -> DestroyResourceArgs<'_> {
    DestroyResourceArgs {
        resource,
        recursive: true,
        unmount: true,
        ..DestroyResourceArgs::default()
    }
}

fn doomed_tree(live: &Live, scratch: &str, side: &str, source: &str) -> String {
    let top = format!("{scratch}/{side}");
    filesystem(live, &top);
    filesystem(live, &format!("{top}/a"));
    snapshot(live, &format!("{top}/a@s"));
    live.zfs
        .clone_snapshot(&CloneSnapshotArgs::new(&format!("{top}/a@s"), &format!("{top}/c")))
        .unwrap();
    create_volume(live, &format!("{top}/v"), 16 << 20);
    snapshot(live, &format!("{top}/v@s"));
    snapshot(live, &format!("{top}@s"));
    run("sh", &["-c", &format!("zfs send {source}@1 | zfs recv -u {top}/a/x")]);
    cut_receive(&format!("-i @1 {source}@2"), "", &format!("{top}/a/x"));
    filesystem(live, &format!("{top}/r"));
    cut_receive(&format!("{source}@1"), "-F", &format!("{top}/r"));
    mount(live, &top);
    let point = get("mountpoint", &format!("{top}/a"));
    std::fs::read_dir(format!("{point}/.zfs/snapshot/s"))
        .unwrap()
        .for_each(drop);
    assert!(mounts(&top).contains(&format!("{top}/a@s")), "{:?}", mounts(&top));
    top
}

#[test]
fn a_tree_destroyed_here_goes_as_zfs_destroy_r_takes_its_twin_with_its_receive_states_and_mounted_snapshots() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-tree", &[]);
    let base = scratch.mount_point().display().to_string();
    let source = format!("{}/source", scratch.0);
    stream_source(&live, &source);
    let ours = doomed_tree(&live, &scratch.0, "ours", &source);
    let cli = doomed_tree(&live, &scratch.0, "cli", &source);
    let elsewhere = format!("{base}/ours-snapshot");
    live.zfs
        .mount_resource(&MountResourceArgs {
            resource: &format!("{ours}@s"),
            mount_point: Some(&elsewhere),
            ..MountResourceArgs::default()
        })
        .unwrap();
    assert!(mounts(&ours).contains(&format!("{ours}@s")), "{:?}", mounts(&ours));
    let before = (names(&ours), mounts(&ours));
    let refused = live.zfs.destroy_resource(&DestroyResourceArgs {
        unmount: false,
        ..recursive(&ours)
    });
    assert_eq!(points_in_the_way(refused), points_outside_zfs_snapshot(&ours));
    assert_eq!((names(&ours), mounts(&ours)), before);
    live.zfs.destroy_resource(&recursive(&ours)).unwrap();
    run("zfs", &["destroy", "-r", &cli]);
    for (top, side) in [(&ours, "ours"), (&cli, "cli")] {
        assert_eq!(names(top), Vec::<String>::new(), "{side}");
        assert_eq!(mounts(top), Vec::<String>::new(), "{side}");
        assert!(!Path::new(&format!("{base}/{side}")).exists(), "{side}");
    }
}

#[test]
fn a_tree_beneath_a_name_too_long_for_a_receive_of_its_own_is_destroyed_with_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-long", &[]);
    let long = format!("{}/{}", scratch.0, "x".repeat(254 - scratch.0.len()));
    assert_eq!(long.len(), 255);
    filesystem(&live, &long);
    live.zfs.destroy_resource(&recursive(&scratch.0)).unwrap();
    assert_eq!(names(&scratch.0), Vec::<String>::new());
}

#[test]
fn the_destroy_program_leaves_a_filesystem_created_again_under_its_name_since_it_was_read() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-guid", &[]);
    let name = format!("{}/x", scratch.0);
    filesystem(&live, &name);
    let read: u64 = get("guid", &name).parse().unwrap();
    live.zfs
        .destroy_resource(&DestroyResourceArgs {
            resource: &name,
            ..DestroyResourceArgs::default()
        })
        .unwrap();
    filesystem(&live, &name);
    let now = get("guid", &name);
    destroy_by_program(&live, &name, read);
    assert_eq!(get("guid", &name), now);
    destroy_by_program(&live, &name, now.parse().unwrap());
    assert_eq!(names(&name), Vec::<String>::new());
}

#[test]
fn a_filesystem_destroyed_on_its_own_here_goes_as_zfs_destroy_takes_its_twin_and_its_locked_mount_point_goes_too() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-alone", &[]);
    let base = scratch.mount_point().display().to_string();
    let source = format!("{}/source", scratch.0);
    stream_source(&live, &source);
    for side in ["ours", "cli"] {
        let alone = format!("{}/{side}", scratch.0);
        filesystem(&live, &alone);
        cut_receive(&format!("{source}@1"), "-F", &alone);
        mount(&live, &alone);
        let locked = format!("{}/{side}-locked", scratch.0);
        filesystem(&live, &locked);
        std::fs::create_dir(format!("{base}/{side}-locked")).unwrap();
        run("chattr", &["+i", &format!("{base}/{side}-locked")]);
        let kept = format!("{}/{side}-kept", scratch.0);
        filesystem(&live, &kept);
        snapshot(&live, &format!("{kept}@s"));
    }
    let alone = |resource: &str, unmount| {
        live.zfs.destroy_resource(&DestroyResourceArgs {
            resource,
            unmount,
            ..DestroyResourceArgs::default()
        })
    };
    let ours = format!("{}/ours", scratch.0);
    let token = get("receive_resume_token", &ours);
    assert_eq!(
        points_in_the_way(alone(&ours, false)),
        [Path::new(&format!("{base}/ours"))]
    );
    assert_eq!(get("receive_resume_token", &ours), token);
    alone(&ours, true).unwrap();
    alone(&format!("{}/ours-locked", scratch.0), false).unwrap();
    let kept = format!("{}/ours-kept", scratch.0);
    let Err(e @ Error::ResourceRefused { .. }) = alone(&kept, false) else {
        panic!("destroyed with a snapshot")
    };
    let Error::ResourceRefused { reason, .. } = &e else {
        unreachable!()
    };
    assert_eq!(*reason, ResourceRefusal::HasDependents(vec![format!("{kept}@s")]));
    assert_eq!(e.errno(), Some(Errno::EEXIST));
    run("zfs", &["destroy", &format!("{}/cli", scratch.0)]);
    run("zfs", &["destroy", &format!("{}/cli-locked", scratch.0)]);
    assert!(!zfs_succeeds(&["destroy", &format!("{}/cli-kept", scratch.0)]));
    for side in ["ours", "cli"] {
        assert_eq!(names(&format!("{}/{side}", scratch.0)), Vec::<String>::new(), "{side}");
        assert_eq!(
            names(&format!("{}/{side}-locked", scratch.0)),
            Vec::<String>::new(),
            "{side}"
        );
        assert_eq!(
            names(&format!("{}/{side}-kept", scratch.0)),
            [
                format!("{}/{side}-kept", scratch.0),
                format!("{}/{side}-kept@s", scratch.0)
            ],
            "{side}"
        );
        assert!(!Path::new(&format!("{base}/{side}")).exists(), "{side}");
    }
    assert!(!Path::new(&format!("{base}/ours-locked")).exists());
    assert!(Path::new(&format!("{base}/cli-locked")).exists());
}

#[test]
fn a_destroy_refused_for_a_child_leaves_the_interrupted_receive_of_its_parent() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-receiving", &[]);
    let source = format!("{}/source", scratch.0);
    let parent = format!("{}/parent", scratch.0);
    let child = format!("{parent}/child");
    stream_source(&live, &source);
    filesystem(&live, &parent);
    filesystem(&live, &child);
    cut_receive(&format!("{source}@1"), "-F", &parent);
    let token = get("receive_resume_token", &parent);
    let refused = live.zfs.destroy_resource(&DestroyResourceArgs {
        resource: &parent,
        ..DestroyResourceArgs::default()
    });
    let Err(Error::ResourceRefused { reason, .. }) = refused else {
        panic!("{refused:?}")
    };
    assert_eq!(reason, ResourceRefusal::HasDependents(vec![child]));
    assert_eq!(get("receive_resume_token", &parent), token);
}

#[test]
fn a_locked_mount_point_left_with_files_stays_locked_when_its_filesystem_is_destroyed_here_as_with_zfs_destroy() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-locked-full", &[]);
    let base = scratch.mount_point().display().to_string();
    for side in ["ours", "cli"] {
        filesystem(&live, &format!("{}/{side}", scratch.0));
        std::fs::create_dir(format!("{base}/{side}")).unwrap();
        std::fs::write(format!("{base}/{side}/left"), b"left").unwrap();
        run("chattr", &["+i", &format!("{base}/{side}")]);
    }
    live.zfs
        .destroy_resource(&DestroyResourceArgs {
            resource: &format!("{}/ours", scratch.0),
            ..DestroyResourceArgs::default()
        })
        .unwrap();
    run("zfs", &["destroy", &format!("{}/cli", scratch.0)]);
    for side in ["ours", "cli"] {
        assert_eq!(names(&format!("{}/{side}", scratch.0)), Vec::<String>::new(), "{side}");
        assert!(immutable(&format!("{base}/{side}")), "{side}");
    }
}

#[test]
fn a_busy_mount_of_a_filesystem_on_its_own_is_left_with_nothing_destroyed() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-busy", &[]);
    let busy = format!("{}/busy", scratch.0);
    filesystem(&live, &busy);
    mount(&live, &busy);
    let held = std::fs::File::create(format!("{}/held", get("mountpoint", &busy))).unwrap();
    let e = live
        .zfs
        .destroy_resource(&DestroyResourceArgs {
            resource: &busy,
            unmount: true,
            ..DestroyResourceArgs::default()
        })
        .unwrap_err();
    assert!(matches!(e, Error::Unmount { .. }), "{e:?}");
    assert_eq!(e.errno(), Some(Errno::EBUSY));
    assert_eq!(names(&busy), std::slice::from_ref(&busy));
    assert_eq!(mounts(&busy), std::slice::from_ref(&busy));
    drop(held);
}

#[test]
fn a_held_snapshot_is_left_with_its_tags_and_what_it_keeps_deferred_when_asked_and_goes_once_holds_are_released() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-held", &[]);
    let top = format!("{}/t", scratch.0);
    let held = format!("{top}/a@keep");
    for name in [&top, &format!("{top}/a"), &format!("{top}/b")] {
        filesystem(&live, name);
    }
    snapshot(&live, &held);
    snapshot(&live, &format!("{top}/a@free"));
    live.zfs
        .hold_snapshots(&HoldSnapshotsArgs {
            snapshots: Snapshots::Named(&[&held]),
            tag: "keep",
        })
        .unwrap();
    mount(&live, &top);
    let e = live.zfs.destroy_resource(&recursive(&top)).unwrap_err();
    let causes: Vec<(&str, Errno, &[String])> = e
        .root_causes()
        .iter()
        .map(|failure| (failure.name.as_str(), failure.errno, failure.holds.as_slice()))
        .collect();
    assert_eq!(causes, [(held.as_str(), Errno::EBUSY, &["keep".to_owned()][..])]);
    assert_eq!(names(&top), [top.clone(), format!("{top}/a"), held.clone()]);
    assert_eq!(mounts(&top), Vec::<String>::new());
    let e = live
        .zfs
        .destroy_resource(&DestroyResourceArgs {
            defer: true,
            ..recursive(&top)
        })
        .unwrap_err();
    let causes: Vec<(&str, Errno)> = e
        .root_causes()
        .iter()
        .map(|failure| (failure.name.as_str(), failure.errno))
        .collect();
    assert_eq!(causes, [(format!("{top}/a").as_str(), Errno::EBUSY)]);
    assert_eq!(get("defer_destroy", &held), "on");
    live.zfs
        .destroy_resource(&DestroyResourceArgs {
            release_holds: true,
            ..recursive(&top)
        })
        .unwrap();
    assert_eq!(names(&top), Vec::<String>::new());
}

fn cloned_tree(live: &Live, scratch: &str, side: &str) -> (String, String) {
    let top = format!("{scratch}/{side}");
    let clone = format!("{top}-c");
    filesystem(live, &top);
    filesystem(live, &format!("{top}/a"));
    snapshot(live, &format!("{top}/a@s"));
    live.zfs
        .clone_snapshot(&CloneSnapshotArgs::new(&format!("{top}/a@s"), &clone))
        .unwrap();
    filesystem(live, &format!("{clone}/x"));
    snapshot(live, &format!("{clone}@s"));
    mount(live, &top);
    mount(live, &clone);
    (top, clone)
}

#[test]
fn a_clone_outside_the_tree_is_refused_unless_clones_go_too_as_zfs_destroy_refuses_and_takes_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-clones", &[]);
    let (ours, ours_clone) = cloned_tree(&live, &scratch.0, "ours");
    let (cli, cli_clone) = cloned_tree(&live, &scratch.0, "cli");
    let before = |top: &str, clone: &str| (names(top), names(clone), mounts(top), mounts(clone));
    let ours_before = before(&ours, &ours_clone);
    let cli_before = before(&cli, &cli_clone);
    let Err(Error::ResourceRefused { reason, .. }) = live.zfs.destroy_resource(&recursive(&ours)) else {
        panic!("destroyed with a clone outside")
    };
    assert_eq!(reason, ResourceRefusal::HasClones(vec![ours_clone.clone()]));
    assert!(!zfs_succeeds(&["destroy", "-r", &cli]));
    assert_eq!(before(&ours, &ours_clone), ours_before);
    assert_eq!(before(&cli, &cli_clone), cli_before);
    live.zfs
        .destroy_resource(&DestroyResourceArgs {
            clones: true,
            ..recursive(&ours)
        })
        .unwrap();
    run("zfs", &["destroy", "-R", &cli]);
    for (top, clone) in [(&ours, &ours_clone), (&cli, &cli_clone)] {
        assert_eq!(names(top), Vec::<String>::new(), "{top}");
        assert_eq!(names(clone), Vec::<String>::new(), "{clone}");
        assert_eq!(mounts(clone), Vec::<String>::new(), "{clone}");
    }
}

fn clones_of_a_snapshot(live: &Live, scratch: &str, side: &str) -> [String; 3] {
    let fs = format!("{scratch}/{side}");
    let [c, d] = [format!("{fs}-c"), format!("{fs}-d")];
    filesystem(live, &fs);
    snapshot(live, &format!("{fs}@s"));
    snapshot(live, &format!("{fs}@t"));
    live.zfs
        .clone_snapshot(&CloneSnapshotArgs::new(&format!("{fs}@s"), &c))
        .unwrap();
    filesystem(live, &format!("{c}/x"));
    snapshot(live, &format!("{c}@y"));
    live.zfs
        .clone_snapshot(&CloneSnapshotArgs::new(&format!("{c}@y"), &d))
        .unwrap();
    for name in [&fs, &c, &d] {
        mount(live, name);
    }
    [fs, c, d]
}

#[test]
fn the_clones_of_a_snapshot_destroyed_here_go_with_it_as_zfs_destroy_with_dependents_takes_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-snapshot-clones", &[]);
    let ours = clones_of_a_snapshot(&live, &scratch.0, "ours");
    let cli = clones_of_a_snapshot(&live, &scratch.0, "cli");
    live.zfs
        .destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: Snapshots::Named(&[&format!("{}@s", ours[0])]),
            clones: true,
            unmount: true,
            ..DestroySnapshotsArgs::default()
        })
        .unwrap();
    run("zfs", &["destroy", "-R", &format!("{}@s", cli[0])]);
    for [fs, c, d] in [&ours, &cli] {
        assert_eq!(names(fs), [fs.clone(), format!("{fs}@t")]);
        assert_eq!(mounts(fs), std::slice::from_ref(fs));
        for gone in [c, d] {
            assert_eq!(names(gone), Vec::<String>::new(), "{gone}");
            assert_eq!(mounts(gone), Vec::<String>::new(), "{gone}");
        }
    }
}

#[test]
fn a_snapshot_the_kernel_mounted_in_zfs_snapshot_goes_here_but_one_mounted_elsewhere_only_once_it_is_unmounted() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "destroy-mounted-snapshots", &[]);
    let base = scratch.mount_point().display().to_string();
    let [used, elsewhere] = ["used", "elsewhere"].map(|name| format!("{}@{name}", scratch.0));
    for independently in [false, true] {
        snapshot(&live, &used);
        snapshot(&live, &elsewhere);
        std::fs::read_dir(format!("{base}/.zfs/snapshot/used"))
            .unwrap()
            .for_each(drop);
        live.zfs
            .mount_resource(&MountResourceArgs {
                resource: &elsewhere,
                mount_point: Some(&format!("{base}/elsewhere")),
                ..MountResourceArgs::default()
            })
            .unwrap();
        assert_eq!(mounts(&scratch.0), [scratch.0.clone(), elsewhere.clone(), used.clone()]);
        let destroy = |snapshot: &str, unmount| {
            live.zfs.destroy_snapshots(&DestroySnapshotsArgs {
                snapshots: Snapshots::Named(&[snapshot]),
                unmount,
                independently,
                ..DestroySnapshotsArgs::default()
            })
        };
        destroy(&used, false).unwrap();
        let e = destroy(&elsewhere, false).unwrap_err();
        assert_eq!(e.errno(), Some(Errno::EBUSY), "{e:?}");
        assert_eq!(names(&scratch.0), [scratch.0.clone(), elsewhere.clone()]);
        destroy(&elsewhere, true).unwrap();
        assert_eq!(names(&scratch.0), std::slice::from_ref(&scratch.0));
        assert_eq!(mounts(&scratch.0), std::slice::from_ref(&scratch.0));
    }
}

#[test]
fn a_rollback_here_that_destroys_clones_leaves_what_zfs_rollback_with_dependents_leaves_of_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "rollback-clones", &[]);
    let twin = |side: &str| {
        let fs = format!("{}/{side}", scratch.0);
        filesystem(&live, &fs);
        for name in ["a", "b", "c"] {
            snapshot(&live, &format!("{fs}@{name}"));
        }
        let clone = format!("{fs}-c");
        live.zfs
            .clone_snapshot(&CloneSnapshotArgs::new(&format!("{fs}@b"), &clone))
            .unwrap();
        mount(&live, &fs);
        mount(&live, &clone);
        (fs, clone)
    };
    let (ours, ours_clone) = twin("ours");
    let (cli, cli_clone) = twin("cli");
    live.zfs
        .rollback_resource(&RollbackResourceArgs {
            snapshot: &format!("{ours}@a"),
            destroy_clones: true,
            unmount: true,
            ..RollbackResourceArgs::default()
        })
        .unwrap();
    run("zfs", &["rollback", "-R", &format!("{cli}@a")]);
    for (fs, clone) in [(&ours, &ours_clone), (&cli, &cli_clone)] {
        assert_eq!(names(fs), [fs.clone(), format!("{fs}@a")]);
        assert_eq!(mounts(fs), std::slice::from_ref(fs));
        assert_eq!(names(clone), Vec::<String>::new(), "{clone}");
        assert_eq!(mounts(clone), Vec::<String>::new(), "{clone}");
    }
}

#[test]
fn a_user_is_refused_a_destroy_by_the_kernel_and_nothing_changes() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    for (resource, recursive) in [
        (format!("{}/order", live.pool), true),
        (format!("{}/fs/child", live.pool), false),
        (format!("{}/vol", live.pool), false),
    ] {
        let before = (names(&resource), mounts(&resource));
        let e = live
            .zfs
            .destroy_resource(&DestroyResourceArgs {
                resource: &resource,
                recursive,
                ..DestroyResourceArgs::default()
            })
            .unwrap_err();
        assert_eq!(e.errno(), Some(Errno::EPERM), "{resource}: {e:?}");
        assert!(matches!(e, Error::Ioctl(_)), "{resource}: {e:?}");
        assert_eq!((names(&resource), mounts(&resource)), before, "{resource}");
    }
}
