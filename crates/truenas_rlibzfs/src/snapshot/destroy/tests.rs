// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::Ioc;

use super::*;
use crate::resource::mounts::fake;
use crate::snapshot::model::{Model, kernel, mounts_in_the_way, names, state};
use crate::snapshot::select::SnapshotTree;

fn tree() -> Model {
    Model::new(
        &[
            ("tank", 1),
            ("tank@s", 2),
            ("tank/a", 3),
            ("tank/a@s", 4),
            ("tank/a@t", 5),
            ("tank/b", 6),
            ("tank/b@t", 7),
        ],
        &[],
    )
}

fn destroyed(changes: &[(Ioc, String, NvList)]) -> Vec<String> {
    let (ioc, _, sent) = changes.last().unwrap();
    assert_eq!(*ioc, Ioc::DestroySnaps);
    let mut names = names(sent.lookup("snaps").unwrap());
    names.sort();
    names
}

#[test]
fn every_snapshot_of_a_tree_and_one_name_of_a_tree_are_each_destroyed_in_one_ioctl() {
    let (zfs, model) = kernel(tree());
    zfs.destroy_snapshots(&DestroySnapshotsArgs {
        snapshots: Snapshots::Tree(SnapshotTree {
            resource: "tank",
            name: "s",
            exclude: &[],
        }),
        ..DestroySnapshotsArgs::default()
    })
    .unwrap();
    assert_eq!(destroyed(&state(&model).changes()), ["tank/a@s", "tank/b@s", "tank@s"]);
    zfs.destroy_snapshots(&DestroySnapshotsArgs {
        snapshots: Snapshots::All {
            resource: "tank",
            recursive: true,
        },
        defer: true,
        ..DestroySnapshotsArgs::default()
    })
    .unwrap();
    let model = state(&model);
    let changes = model.changes();
    assert_eq!(changes.len(), 2);
    assert_eq!(destroyed(&changes), ["tank/a@t", "tank/b@t"]);
    assert!(changes[1].2.contains("defer"));
    assert_eq!(
        model.history(),
        ["p: zfs destroy -r tank@s", "p: zfs destroy -d -r tank@%"]
    );
}

#[test]
fn snapshots_are_sent_without_a_read_of_each_though_some_do_not_exist_and_an_empty_list_sends_nothing() {
    let (zfs, model) = kernel(tree());
    zfs.destroy_snapshots(&DestroySnapshotsArgs::default()).unwrap();
    let given = ["tank/a@gone", "tank/b@t", "tank/c@t"];
    zfs.destroy_snapshots(&DestroySnapshotsArgs {
        snapshots: Snapshots::Named(&given),
        ..DestroySnapshotsArgs::default()
    })
    .unwrap();
    let model = state(&model);
    let sent: Vec<Ioc> = model.sent.iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(sent, [Ioc::DestroySnaps, Ioc::LogHistory]);
    assert_eq!(destroyed(&model.changes()), given);
    assert!(!model.resources.contains_key("tank/b@t"));
    assert_eq!(model.history(), ["p: zfs destroy tank/a@gone tank/b@t tank/c@t"]);
}

#[test]
fn the_holds_are_released_before_the_snapshots_go_only_when_asked() {
    let mut model = tree();
    model
        .holds
        .entry("tank/a@s".to_owned())
        .or_default()
        .insert("keep".to_owned(), 1);
    let (zfs, model) = kernel(model);
    let mut args = DestroySnapshotsArgs {
        snapshots: Snapshots::Named(&["tank/a@s", "tank@s"]),
        ..DestroySnapshotsArgs::default()
    };
    assert!(zfs.destroy_snapshots(&args).is_err());
    args.release_holds = true;
    zfs.destroy_snapshots(&args).unwrap();
    let model = state(&model);
    let order: Vec<Ioc> = model.changes().iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(order, [Ioc::DestroySnaps, Ioc::Release, Ioc::DestroySnaps]);
    assert!(!model.resources.contains_key("tank/a@s"));
}

fn cloned(tags: &[&str]) -> Model {
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/a", 2),
            ("tank/a@s", 3),
            ("tank/a@t", 4),
            ("tank/c", 5),
            ("tank/c@x", 6),
            ("tank/d", 7),
        ],
        &[],
    );
    model.snapshot_with("tank/a@s", &["tank/c"], &[]);
    model.snapshot_with("tank/c@x", &["tank/d"], tags);
    model
}

#[test]
fn the_clones_of_snapshots_go_first_in_one_program_and_the_snapshots_after_them_or_not_at_all_when_one_is_left() {
    let _mounts = fake::install();
    let args = DestroySnapshotsArgs {
        snapshots: Snapshots::Named(&["tank/a@s"]),
        clones: true,
        ..DestroySnapshotsArgs::default()
    };
    let (zfs, model) = kernel(cloned(&[]));
    zfs.destroy_snapshots(&args).unwrap();
    let state_now = state(&model);
    assert_eq!(state_now.programs(), [["tank/d", "tank/c@x", "tank/c"]]);
    assert_eq!(destroyed(&state_now.changes()), ["tank/a@s"]);
    assert_eq!(
        state_now.resources.keys().collect::<Vec<_>>(),
        ["tank", "tank/a", "tank/a@t"]
    );
    assert_eq!(state_now.history(), ["p: zfs destroy -R tank/a@s"]);
    drop(state_now);
    let (zfs, model) = kernel(cloned(&["keep"]));
    let e = zfs.destroy_snapshots(&args).unwrap_err();
    let causes: Vec<&str> = e.root_causes().iter().map(|failure| failure.name.as_str()).collect();
    assert_eq!(causes, ["tank/c@x"]);
    let state = state(&model);
    let changes: Vec<Ioc> = state.changes().iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(changes, [Ioc::ChannelProgram]);
    assert!(state.resources.contains_key("tank/a@s"));
}

#[test]
fn snapshots_destroyed_independently_go_when_they_can_and_the_rest_come_back_with_their_holds_and_no_line() {
    let _mounts = fake::install();
    let mut model = tree();
    model.snapshot_with("tank/a@s", &[], &["keep"]);
    let (zfs, model) = kernel(model);
    let e = zfs
        .destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: Snapshots::Named(&["tank/a@s", "tank/b@t", "tank/a@gone"]),
            independently: true,
            ..DestroySnapshotsArgs::default()
        })
        .unwrap_err();
    let Error::NotDestroyed { failures, .. } = &e else {
        panic!("{e:?}")
    };
    let left: Vec<(&str, Errno, &[String])> = failures
        .iter()
        .map(|failure| (failure.name.as_str(), failure.errno, failure.holds.as_slice()))
        .collect();
    assert_eq!(left, [("tank/a@s", Errno::EBUSY, &["keep".to_owned()][..])]);
    {
        let state = state(&model);
        assert_eq!(state.programs(), [["tank/a@s", "tank/b@t"]]);
        assert!(!state.resources.contains_key("tank/b@t"));
        assert!(state.history().is_empty());
    }
    zfs.destroy_snapshots(&DestroySnapshotsArgs {
        snapshots: Snapshots::Named(&["tank/a@gone"]),
        independently: true,
        ..DestroySnapshotsArgs::default()
    })
    .unwrap();
    zfs.destroy_snapshots(&DestroySnapshotsArgs {
        snapshots: Snapshots::Named(&["tank/a@t", "tank/a@gone"]),
        independently: true,
        ..DestroySnapshotsArgs::default()
    })
    .unwrap();
    let state = state(&model);
    assert_eq!(state.history(), ["p: zfs destroy tank/a@t"]);
    assert!(state.changes().iter().all(|(ioc, ..)| *ioc != Ioc::DestroySnaps));
}

#[test]
fn snapshots_destroyed_independently_follow_their_clones_in_the_same_program() {
    let _mounts = fake::install();
    let (zfs, model) = kernel(cloned(&["keep"]));
    let e = zfs
        .destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: Snapshots::Named(&["tank/a@s", "tank/c@x", "tank/a@t"]),
            clones: true,
            independently: true,
            ..DestroySnapshotsArgs::default()
        })
        .unwrap_err();
    let state = state(&model);
    assert_eq!(
        state.programs(),
        [["tank/d", "tank/c@x", "tank/c", "tank/a@s", "tank/a@t"]]
    );
    let causes: Vec<&str> = e.root_causes().iter().map(|failure| failure.name.as_str()).collect();
    assert_eq!(causes, ["tank/c@x"]);
    let Error::NotDestroyed { failures, .. } = &e else {
        panic!("{e:?}")
    };
    assert_eq!(failures.iter().filter(|failure| failure.name == "tank/c@x").count(), 1);
    let snapshot = failures.iter().find(|failure| failure.name == "tank/a@s").unwrap();
    assert_eq!(
        (snapshot.errno, snapshot.clones.as_slice()),
        (Errno::EEXIST, &["tank/c".to_owned()][..])
    );
    assert!(!state.resources.contains_key("tank/a@t"));
}

#[test]
fn a_mount_of_a_clone_or_of_a_snapshot_elsewhere_leaves_every_clone_and_snapshot_unless_the_mounts_go_too() {
    let mounts = fake::install();
    for (name, point) in [
        ("tank/a", "/mnt/a"),
        ("tank/a@s", "/elsewhere"),
        ("tank/c@x", "/mnt/c/.zfs/snapshot/x"),
        ("tank/d", "/mnt/d"),
    ] {
        mounts.get().mount_at(name, point);
    }
    let (zfs, model) = kernel(cloned(&[]));
    let mut args = DestroySnapshotsArgs {
        snapshots: Snapshots::Named(&["tank/a@s"]),
        clones: true,
        ..DestroySnapshotsArgs::default()
    };
    assert_eq!(
        mounts_in_the_way(zfs.destroy_snapshots(&args)),
        ["/mnt/d", "/elsewhere"]
    );
    args.independently = true;
    assert_eq!(mounts_in_the_way(zfs.destroy_snapshots(&args)), ["/mnt/d"]);
    assert!(state(&model).changes().is_empty());
    assert_eq!(mounts.get().points().len(), 4);
    args.independently = false;
    args.unmount = true;
    zfs.destroy_snapshots(&args).unwrap();
    assert_eq!(mounts.get().points(), ["/mnt/a"]);
    assert_eq!(
        state(&model).resources.keys().collect::<Vec<_>>(),
        ["tank", "tank/a", "tank/a@t"]
    );
}

#[test]
fn a_snapshot_mounted_in_zfs_snapshot_goes_but_one_mounted_elsewhere_is_left_unless_its_mount_goes_too() {
    for independently in [false, true] {
        let mounts = fake::install();
        for (name, point) in [
            ("tank/a", "/mnt/a"),
            ("tank/a@s", "/mnt/a/.zfs/snapshot/s"),
            ("tank/a@t", "/elsewhere"),
        ] {
            mounts.get().mount_at(name, point);
        }
        let (zfs, model) = kernel(tree());
        let destroy = |snapshot, unmount| {
            zfs.destroy_snapshots(&DestroySnapshotsArgs {
                snapshots: Snapshots::Named(&[snapshot]),
                unmount,
                independently,
                ..DestroySnapshotsArgs::default()
            })
        };
        destroy("tank/a@s", false).unwrap();
        let e = destroy("tank/a@t", false).unwrap_err();
        assert_eq!(e.errno(), Some(Errno::EBUSY), "{e:?}");
        assert_eq!(mounts.get().points(), ["/mnt/a", "/elsewhere"]);
        assert!(state(&model).resources.contains_key("tank/a@t"));
        destroy("tank/a@t", true).unwrap();
        assert_eq!(mounts.get().points(), ["/mnt/a"]);
        assert!(!state(&model).resources.contains_key("tank/a@t"));
    }
}
