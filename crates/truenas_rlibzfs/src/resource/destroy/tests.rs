// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CString;
use std::path::PathBuf;

use truenas_nvpair::NvValue;
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;
use crate::resource::mounts::fake;
use crate::resource::tests::Scratch;
use crate::snapshot::model::{Model, guid, kernel, mounts_in_the_way, prop_entry, state};

impl Scratch {
    fn mount_point(&self, model: &mut Model, resource: &str, at: &str) -> PathBuf {
        let point = self.0.join(at);
        std::fs::create_dir_all(&point).unwrap();
        let value = NvValue::String(CString::new(point.to_str().unwrap()).unwrap());
        model
            .props
            .entry(resource.to_owned())
            .or_default()
            .push("mountpoint", prop_entry(value, Some(resource)))
            .unwrap();
        point
    }
}

fn recursive(resource: &str) -> DestroyResourceArgs<'_> {
    DestroyResourceArgs {
        resource,
        recursive: true,
        ..DestroyResourceArgs::default()
    }
}

#[test]
fn a_tree_goes_in_one_program_what_is_beneath_first_and_a_snapshot_after_its_clones_then_its_mount_point_directories() {
    let _mounts = fake::install();
    let scratch = Scratch::new("destroy-tree");
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/t", 2),
            ("tank/t/a", 3),
            ("tank/t/a/%recv", 9),
            ("tank/t/a@s", 4),
            ("tank/t/b", 5),
            ("tank/t/v", 6),
            ("tank/t/v@s", 7),
            ("tank/t@s", 8),
        ],
        &["tank/t/v"],
    );
    model.snapshot_with("tank/t/a@s", &["tank/t/b"], &[]);
    let top = scratch.mount_point(&mut model, "tank/t", "t");
    scratch.mount_point(&mut model, "tank/t/a", "t/a");
    scratch.mount_point(&mut model, "tank/t/b", "t/b");
    let (zfs, model) = kernel(model);
    zfs.destroy_resource(&recursive("tank/t")).unwrap();
    let state = state(&model);
    assert_eq!(
        state.programs(),
        [[
            "tank/t/a/%recv",
            "tank/t/b",
            "tank/t/a@s",
            "tank/t/a",
            "tank/t/v@s",
            "tank/t/v",
            "tank/t@s",
            "tank/t",
        ]]
    );
    assert_eq!(state.changes().len(), 1);
    assert_eq!(state.resources.keys().collect::<Vec<_>>(), ["tank"]);
    assert_eq!(state.history(), ["p: zfs destroy -r tank/t"]);
    assert!(!top.exists());
}

#[test]
fn a_clone_outside_the_tree_is_refused_unless_clones_go_too_and_then_it_goes_with_its_tree_before_its_origin() {
    let _mounts = fake::install();
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/t", 2),
            ("tank/t@s", 3),
            ("tank/t-c", 4),
            ("tank/t-c/x", 5),
            ("tank/t-c@s2", 6),
        ],
        &[],
    );
    model.snapshot_with("tank/t@s", &["tank/t-c"], &[]);
    let (zfs, model) = kernel(model);
    let Err(Error::ResourceRefused { reason, .. }) = zfs.destroy_resource(&recursive("tank/t")) else {
        panic!("destroyed with a clone outside");
    };
    assert_eq!(reason, ResourceRefusal::HasClones(vec!["tank/t-c".to_owned()]));
    assert!(state(&model).changes().is_empty());
    zfs.destroy_resource(&DestroyResourceArgs {
        clones: true,
        ..recursive("tank/t")
    })
    .unwrap();
    let state = state(&model);
    assert_eq!(
        state.programs(),
        [["tank/t-c/x", "tank/t-c@s2", "tank/t-c", "tank/t@s", "tank/t"]]
    );
    assert_eq!(state.resources.keys().collect::<Vec<_>>(), ["tank"]);
    assert_eq!(state.history(), ["p: zfs destroy -R tank/t"]);
}

fn held_tree() -> Model {
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/t", 2),
            ("tank/t/a", 3),
            ("tank/t/a@s", 4),
            ("tank/t/b", 5),
            ("tank/t/b@held", 6),
            ("tank/t/c", 7),
        ],
        &[],
    );
    model.snapshot_with("tank/t/a@s", &["tank/t/b"], &[]);
    model.snapshot_with("tank/t/b@held", &[], &["keep"]);
    model
}

#[test]
fn what_cannot_go_is_left_with_a_held_snapshot_and_its_tags_as_the_root_cause_and_holds_go_first_only_when_asked() {
    let _mounts = fake::install();
    let scratch = Scratch::new("destroy-held");
    let mut model = held_tree();
    let left = scratch.mount_point(&mut model, "tank/t/a", "a");
    let gone = scratch.mount_point(&mut model, "tank/t/c", "c");
    let (zfs, model) = kernel(model);
    let e = zfs.destroy_resource(&recursive("tank/t")).unwrap_err();
    assert!(left.exists());
    assert!(!gone.exists());
    let Error::NotDestroyed { failures, .. } = &e else {
        panic!("{e:?}")
    };
    let left: Vec<(&str, Errno, &[String], &[String])> = failures
        .iter()
        .map(|failure| {
            (
                failure.name.as_str(),
                failure.errno,
                failure.holds.as_slice(),
                failure.clones.as_slice(),
            )
        })
        .collect();
    let none: &[String] = &[];
    assert_eq!(
        left,
        [
            ("tank/t/b@held", Errno::EBUSY, &["keep".to_owned()][..], none),
            ("tank/t/b", Errno::EBUSY, none, none),
            ("tank/t/a@s", Errno::EEXIST, none, &["tank/t/b".to_owned()][..]),
            ("tank/t/a", Errno::EBUSY, none, none),
            ("tank/t", Errno::EEXIST, none, none),
        ]
    );
    let causes: Vec<&str> = e.root_causes().iter().map(|failure| failure.name.as_str()).collect();
    assert_eq!(causes, ["tank/t/b@held"]);
    assert_eq!(e.errno(), Some(Errno::EBUSY));
    let state_now = state(&model);
    assert!(!state_now.resources.contains_key("tank/t/c"));
    assert!(state_now.history().is_empty());
    assert!(!state_now.changes().iter().any(|(ioc, ..)| *ioc == Ioc::Release));
    drop(state_now);
    let (zfs, model) = kernel(held_tree());
    zfs.destroy_resource(&DestroyResourceArgs {
        release_holds: true,
        ..recursive("tank/t")
    })
    .unwrap();
    let state = state(&model);
    let changes: Vec<Ioc> = state.changes().iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(changes, [Ioc::Release, Ioc::ChannelProgram]);
    assert_eq!(state.resources.keys().collect::<Vec<_>>(), ["tank"]);
}

#[test]
fn a_tree_with_anything_mounted_is_left_whole_with_its_holds_unless_its_mounts_go_too() {
    let mounts = fake::install();
    for (name, point) in [
        ("tank/other", "/mnt/other"),
        ("tank/t/a@s", "/elsewhere"),
        ("tank/t/b", "/mnt/t/b"),
        ("tank/t/b@held", "/mnt/t/b/.zfs/snapshot/held"),
        ("tank/t/c", "/mnt/t/c"),
    ] {
        mounts.get().mount_at(name, point);
    }
    let (zfs, model) = kernel(held_tree());
    let mut args = DestroyResourceArgs {
        release_holds: true,
        ..recursive("tank/t")
    };
    assert_eq!(
        mounts_in_the_way(zfs.destroy_resource(&args)),
        ["/mnt/t/c", "/mnt/t/b", "/elsewhere"]
    );
    assert!(state(&model).changes().is_empty());
    assert_eq!(mounts.get().points().len(), 5);
    args.unmount = true;
    zfs.destroy_resource(&args).unwrap();
    assert_eq!(mounts.get().points(), ["/mnt/other"]);
    assert_eq!(state(&model).resources.keys().collect::<Vec<_>>(), ["tank"]);
}

#[test]
fn a_resource_created_again_under_its_name_after_the_tree_was_read_is_left_with_those_above_it() {
    let _mounts = fake::install();
    let mut model = Model::new(&[("tank", 1), ("tank/t", 2), ("tank/t/a", 3), ("tank/t/b", 4)], &[]);
    model.recreated_at_first_program = vec!["tank/t/b".to_owned()];
    let (zfs, model) = kernel(model);
    let e = zfs.destroy_resource(&recursive("tank/t")).unwrap_err();
    let Error::NotDestroyed { failures, .. } = &e else {
        panic!("{e:?}")
    };
    let left: Vec<(&str, Errno)> = failures
        .iter()
        .map(|failure| (failure.name.as_str(), failure.errno))
        .collect();
    assert_eq!(left, [("tank/t", Errno::EEXIST)]);
    assert_eq!(
        state(&model).resources.keys().collect::<Vec<_>>(),
        ["tank", "tank/t", "tank/t/b"]
    );
}

#[test]
fn a_caller_without_the_privilege_programs_need_is_refused_before_any_hold_is_released() {
    let _mounts = fake::install();
    let mut model = held_tree();
    model.unprivileged = true;
    let (zfs, model) = kernel(model);
    let e = zfs
        .destroy_resource(&DestroyResourceArgs {
            release_holds: true,
            ..recursive("tank/t")
        })
        .unwrap_err();
    assert_eq!(e.errno(), Some(Errno::EPERM));
    assert!(state(&model).changes().is_empty());
}

#[test]
fn a_deferred_destroy_marks_a_held_snapshot_so_its_filesystem_is_what_is_left_first() {
    let _mounts = fake::install();
    let mut model = Model::new(&[("tank", 1), ("tank/t", 2), ("tank/t@held", 3)], &[]);
    model.snapshot_with("tank/t@held", &[], &["keep"]);
    let (zfs, model) = kernel(model);
    let e = zfs
        .destroy_resource(&DestroyResourceArgs {
            defer: true,
            ..recursive("tank/t")
        })
        .unwrap_err();
    let causes: Vec<(&str, Errno)> = e
        .root_causes()
        .iter()
        .map(|failure| (failure.name.as_str(), failure.errno))
        .collect();
    assert_eq!(causes, [("tank/t", Errno::EBUSY)]);
    assert!(state(&model).resources.contains_key("tank/t@held"));
}

#[test]
fn a_resource_on_its_own_is_left_mounted_with_children_or_snapshots_and_otherwise_goes_with_no_list_of_them() {
    let mounts = fake::install();
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/t", 2),
            ("tank/t@s", 3),
            ("tank/u", 4),
            ("tank/u/x", 5),
            ("tank/w", 6),
        ],
        &[],
    );
    let scratch = Scratch::new("destroy-alone");
    let point = scratch.mount_point(&mut model, "tank/w", "w");
    let resources = model.resources.clone();
    let (zfs, model) = kernel(model);
    let alone = |resource| {
        zfs.destroy_resource(&DestroyResourceArgs {
            resource,
            ..DestroyResourceArgs::default()
        })
    };
    let refusal = |resource| match alone(resource) {
        Err(Error::ResourceRefused { reason, .. }) => reason,
        other => panic!("{resource}: {other:?}"),
    };
    assert_eq!(
        refusal("tank/t"),
        ResourceRefusal::HasDependents(vec!["tank/t@s".to_owned()])
    );
    assert_eq!(
        refusal("tank/u"),
        ResourceRefusal::HasDependents(vec!["tank/u/x".to_owned()])
    );
    assert_eq!(refusal("tank"), ResourceRefusal::IsPool);
    assert!(matches!(refusal("tank/w@s"), ResourceRefusal::BadName(_)));
    assert_eq!(state(&model).resources, resources);
    assert_eq!(mounts.get().calls(), (0, 0));
    state(&model).sent.clear();
    alone("tank/w").unwrap();
    let state = state(&model);
    let sent: Vec<Ioc> = state.sent.iter().map(|(ioc, ..)| *ioc).collect();
    assert_eq!(
        sent,
        [Ioc::ObjsetStats, Ioc::PoolConfigs, Ioc::Destroy, Ioc::LogHistory]
    );
    assert!(!state.resources.contains_key("tank/w"));
    assert_eq!(state.history(), ["p: zfs destroy tank/w"]);
    assert!(!point.exists());
}

#[test]
fn a_mounted_filesystem_on_its_own_is_left_with_every_mount_unless_they_go_too() {
    let mounts = fake::install();
    mounts.get().mount_at("tank/w", "/elsewhere");
    mounts.get().mount_at("tank/w", "/mnt/w");
    let (zfs, model) = kernel(Model::new(&[("tank", 1), ("tank/w", 2)], &[]));
    let mut args = DestroyResourceArgs {
        resource: "tank/w",
        ..DestroyResourceArgs::default()
    };
    assert_eq!(mounts_in_the_way(zfs.destroy_resource(&args)), ["/mnt/w", "/elsewhere"]);
    assert!(state(&model).resources.contains_key("tank/w"));
    assert!(state(&model).history().is_empty());
    assert_eq!(mounts.get().points().len(), 2);
    args.unmount = true;
    zfs.destroy_resource(&args).unwrap();
    assert!(mounts.get().points().is_empty());
    assert!(!state(&model).resources.contains_key("tank/w"));
}

#[test]
fn a_destroy_refused_for_a_child_leaves_the_interrupted_receive_that_the_kernel_would_destroy_first() {
    let _mounts = fake::install();
    let mut model = Model::new(&[("tank", 1), ("tank/t", 2), ("tank/t/%recv", 3), ("tank/t/x", 4)], &[]);
    let token = prop_entry(NvValue::String(c"1-2-3-4".into()), None);
    let props = model.props.entry("tank/t".to_owned()).or_default();
    props.push("receive_resume_token", token).unwrap();
    let (zfs, model) = kernel(model);
    let destroy = || {
        zfs.destroy_resource(&DestroyResourceArgs {
            resource: "tank/t",
            ..DestroyResourceArgs::default()
        })
    };
    assert!(matches!(destroy(), Err(Error::ResourceRefused { .. })));
    assert!(state(&model).resources.contains_key("tank/t/%recv"));
    state(&model).resources.remove("tank/t/x");
    destroy().unwrap();
    assert!(state(&model).resources.keys().eq(["tank"]));
}

#[test]
fn a_resource_another_caller_destroys_after_it_is_read_counts_as_destroyed_without_a_history_line() {
    let _mounts = fake::install();
    let mut model = Model::new(&[("tank", 1), ("tank/w", 2)], &[]);
    model.failing = Some((Ioc::Destroy, Errno::ENOENT));
    let (zfs, model) = kernel(model);
    zfs.destroy_resource(&DestroyResourceArgs {
        resource: "tank/w",
        ..DestroyResourceArgs::default()
    })
    .unwrap();
    assert!(state(&model).history().is_empty());
}

#[test]
fn a_destroy_asks_no_mount_for_its_name_unless_the_kernel_says_a_filesystem_is_busy() {
    let mounts = fake::install();
    for (resource, refusal, destroys, lookups) in [
        ("tank/fs", None, 1, 0),
        ("tank/fs", Some(Errno::EROFS), 1, 0),
        ("tank/vol", Some(Errno::EBUSY), 1, 0),
        ("tank/fs", Some(Errno::EBUSY), 2, 1),
    ] {
        let mut model = Model::new(&[("tank", 1), ("tank/fs", 2), ("tank/vol", 3)], &["tank/vol"]);
        model.failing = refusal.map(|errno| (Ioc::Destroy, errno));
        let (zfs, model) = kernel(model);
        let e = zfs
            .destroy_resource(&DestroyResourceArgs {
                resource,
                ..DestroyResourceArgs::default()
            })
            .err();
        assert_eq!(e.and_then(|e| e.errno()), refusal, "{resource} {refusal:?}");
        assert_eq!(state(&model).changes().len(), destroys, "{resource} {refusal:?}");
        assert_eq!(mounts.get().calls().0, lookups, "{resource} {refusal:?}");
    }
}

#[test]
fn a_long_list_goes_in_order_in_programs_of_the_most_each_takes() {
    let _mounts = fake::install();
    let model = Model::new(&[("tank", 1), ("tank/a", 2), ("tank/b", 3), ("tank/c", 4)], &[]);
    let (zfs, model) = kernel(model);
    let doomed: Vec<Doomed> = ["tank/a", "tank/b", "tank/c"]
        .iter()
        .map(|name| Doomed {
            name: (*name).to_owned(),
            guid: guid(name),
            kind: ZfsType::Filesystem,
            held: false,
            clones: Vec::new(),
            point: None,
        })
        .collect();
    let failed = zfs.destroy_in_programs(&doomed, false, 2).unwrap();
    assert!(failed.is_empty());
    assert_eq!(state(&model).programs(), [vec!["tank/a", "tank/b"], vec!["tank/c"]]);
}
