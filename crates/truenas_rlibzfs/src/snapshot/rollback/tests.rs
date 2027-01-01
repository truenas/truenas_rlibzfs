// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvValue;
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;
use crate::resource::mounts::fake;
use crate::snapshot::model::{Model, kernel, mounts_in_the_way, names, state};

fn listed(model: &mut Model, name: &str, props: &[(&str, u64)]) {
    let list = model.props.entry(name.to_owned()).or_default();
    for &(prop, value) in props {
        let mut entry = NvList::new();
        entry.push("value", value).unwrap();
        list.push(prop, NvValue::Nvlist(entry)).unwrap();
    }
}

fn volume(version: Option<u64>, head: &[(&str, u64)], snapshot_size: u64) -> Model {
    let mut model = Model::new(&[("tank", 1), ("tank/vol", 2), ("tank/vol@to", 3)], &["tank/vol"]);
    model.version = version;
    listed(&mut model, "tank/vol", head);
    listed(&mut model, "tank/vol@to", &[("volsize", snapshot_size)]);
    model
}

fn roll_back_volume(model: Model) -> std::sync::Arc<std::sync::Mutex<Model>> {
    let (zfs, model) = kernel(model);
    zfs.rollback_resource(&RollbackResourceArgs {
        snapshot: "tank/vol@to",
        ..RollbackResourceArgs::default()
    })
    .unwrap();
    model
}

#[test]
fn destroying_what_is_newer_takes_the_snapshots_and_bookmarks_newer_than_the_target_and_no_more() {
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/fs", 2),
            ("tank/fs@old", 5),
            ("tank/fs@to", 10),
            ("tank/fs@new", 11),
            ("tank/fs@newer", 12),
        ],
        &[],
    );
    model.bookmarks.insert("tank/fs#to".to_owned(), 10);
    model.bookmarks.insert("tank/fs#later".to_owned(), 12);
    let (zfs, model) = kernel(model);
    zfs.rollback_resource(&RollbackResourceArgs {
        snapshot: "tank/fs@to",
        destroy_newer: true,
        ..RollbackResourceArgs::default()
    })
    .unwrap();
    let model = state(&model);
    let changes = model.changes();
    let order: Vec<Ioc> = changes.iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(order, [Ioc::DestroySnaps, Ioc::DestroyBookmarks, Ioc::Rollback]);
    let mut snapshots = names(changes[0].2.lookup("snaps").unwrap());
    snapshots.sort();
    assert_eq!(snapshots, ["tank/fs@new", "tank/fs@newer"]);
    assert_eq!(names(&changes[1].2), ["tank/fs#later"]);
    assert_eq!(changes[2].1, "tank/fs");
    assert!(model.resources.contains_key("tank/fs@old") && model.bookmarks.contains_key("tank/fs#to"));
    assert_eq!(model.history(), ["p: zfs rollback -r tank/fs -> tank/fs@to"]);
}

#[test]
fn a_plain_rollback_sends_the_target_and_nothing_else() {
    let (zfs, model) = kernel(Model::new(&[("tank", 1), ("tank/fs", 2), ("tank/fs@to", 3)], &[]));
    zfs.rollback_resource(&RollbackResourceArgs {
        snapshot: "tank/fs@to",
        destroy_newer: false,
        ..RollbackResourceArgs::default()
    })
    .unwrap();
    let model = state(&model);
    let ioctls: Vec<Ioc> = model.sent.iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(ioctls, [Ioc::ObjsetStats, Ioc::Rollback, Ioc::LogHistory]);
    assert_eq!(model.listed, [(Ioc::ObjsetStats, "tank/fs@to".to_owned(), true)]);
    assert_eq!(model.sent[1].2.lookup::<&str>("target").unwrap(), "tank/fs@to");
}

#[test]
fn a_volume_that_reserved_its_whole_size_reserves_its_new_size_after_a_rollback_as_zfs_rollback_does() {
    for (version, prop) in [(None, "refreservation"), (Some(8), "reservation")] {
        let model = roll_back_volume(volume(version, &[("volsize", 2 << 30), (prop, 2 << 30)], 1 << 30));
        let model = state(&model);
        let changes = model.changes();
        let order: Vec<Ioc> = changes.iter().map(|(ioc, ..)| *ioc).collect();
        assert_eq!(order, [Ioc::Rollback, Ioc::SetProp], "{prop}");
        assert_eq!(changes[1].1, "tank/vol");
        assert_eq!(names(&changes[1].2), [prop]);
        assert_eq!(changes[1].2.lookup::<u64>(prop).unwrap(), 1 << 30);
        assert_eq!(model.history(), ["p: zfs rollback tank/vol -> tank/vol@to"]);
    }
}

#[test]
fn a_volume_that_reserves_less_than_its_size_by_the_property_its_pool_uses_or_keeps_its_size_is_left_reserving_it() {
    for (head, snapshot_size, pool_read) in [
        (&[("volsize", 2 << 30), ("refreservation", 1 << 20)][..], 1 << 30, false),
        (&[("volsize", 2 << 30), ("reservation", 2 << 30)][..], 1 << 30, true),
        (&[("volsize", 2 << 30), ("refreservation", 2 << 30)][..], 2 << 30, true),
    ] {
        let model = roll_back_volume(volume(None, head, snapshot_size));
        let model = state(&model);
        let order: Vec<Ioc> = model.changes().iter().map(|(ioc, ..)| *ioc).collect();
        assert_eq!(order, [Ioc::Rollback], "{head:?}");
        let read = model.sent.iter().any(|(ioc, ..)| *ioc == Ioc::PoolStats);
        assert_eq!(read, pool_read, "{head:?}");
    }
}

fn cloned(tags: &[&str]) -> Model {
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/fs", 2),
            ("tank/fs@to", 10),
            ("tank/fs@new", 11),
            ("tank/c", 12),
            ("tank/c@h", 13),
        ],
        &[],
    );
    model.snapshot_with("tank/fs@new", &["tank/c"], &[]);
    model.snapshot_with("tank/c@h", &[], tags);
    model
}

#[test]
fn a_rollback_that_destroys_clones_destroys_those_of_the_newer_snapshots_first_and_nothing_more_when_one_is_left() {
    let _mounts = fake::install();
    let args = RollbackResourceArgs {
        snapshot: "tank/fs@to",
        destroy_clones: true,
        ..RollbackResourceArgs::default()
    };
    let (zfs, model) = kernel(cloned(&[]));
    zfs.rollback_resource(&args).unwrap();
    let state_now = state(&model);
    assert_eq!(state_now.programs(), [["tank/c@h", "tank/c"]]);
    let order: Vec<Ioc> = state_now.changes().iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(order, [Ioc::ChannelProgram, Ioc::DestroySnaps, Ioc::Rollback]);
    assert_eq!(state_now.history(), ["p: zfs rollback -R tank/fs -> tank/fs@to"]);
    drop(state_now);
    let (zfs, model) = kernel(cloned(&["keep"]));
    let e = zfs.rollback_resource(&args).unwrap_err();
    assert!(matches!(e, Error::NotDestroyed { .. }), "{e:?}");
    let state = state(&model);
    let order: Vec<Ioc> = state.changes().iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(order, [Ioc::ChannelProgram]);
    assert!(state.resources.contains_key("tank/fs@new"));
}

#[test]
fn a_mount_of_a_clone_or_of_a_newer_snapshot_elsewhere_refuses_the_rollback_unless_the_mounts_go_too() {
    let mounts = fake::install();
    for (name, point) in [
        ("tank/fs", "/mnt/fs"),
        ("tank/fs@new", "/elsewhere"),
        ("tank/c", "/mnt/c"),
    ] {
        mounts.get().mount_at(name, point);
    }
    let (zfs, model) = kernel(cloned(&[]));
    let mut args = RollbackResourceArgs {
        snapshot: "tank/fs@to",
        destroy_clones: true,
        ..RollbackResourceArgs::default()
    };
    assert_eq!(
        mounts_in_the_way(zfs.rollback_resource(&args)),
        ["/mnt/c", "/elsewhere"]
    );
    assert!(state(&model).changes().is_empty());
    args.unmount = true;
    zfs.rollback_resource(&args).unwrap();
    assert_eq!(mounts.get().points(), ["/mnt/fs"]);
    assert_eq!(
        state(&model).resources.keys().collect::<Vec<_>>(),
        ["tank", "tank/fs", "tank/fs@to"]
    );
}

#[test]
fn a_rollback_without_clones_unmounts_a_newer_snapshot_mounted_elsewhere_only_when_asked() {
    let mounts = fake::install();
    mounts.get().mount_at("tank/fs@new", "/elsewhere");
    let (zfs, model) = kernel(Model::new(
        &[("tank", 1), ("tank/fs", 2), ("tank/fs@to", 3), ("tank/fs@new", 4)],
        &[],
    ));
    let mut args = RollbackResourceArgs {
        snapshot: "tank/fs@to",
        destroy_newer: true,
        ..RollbackResourceArgs::default()
    };
    let e = zfs.rollback_resource(&args).unwrap_err();
    assert_eq!(e.errno(), Some(Errno::EBUSY), "{e:?}");
    assert!(state(&model).resources.contains_key("tank/fs@new"));
    args.unmount = true;
    zfs.rollback_resource(&args).unwrap();
    assert!(mounts.get().points().is_empty());
    assert!(!state(&model).resources.contains_key("tank/fs@new"));
}
