// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;
use crate::resource::ResourceRefusal;
use crate::resource::name::NameError;
use crate::resource::tests::named_refusal;
use crate::snapshot::model::{Model, kernel, names, state};
use crate::snapshot::select::SnapshotTree;

fn tank() -> Model {
    Model::new(
        &[
            ("tank", 1),
            ("tank/a", 2),
            ("tank/a/x", 3),
            ("tank/b", 4),
            ("tank/b/y", 5),
            ("tank/v", 6),
        ],
        &["tank/v"],
    )
}

#[test]
fn a_tree_is_snapshotted_in_one_ioctl_beneath_its_top_but_for_the_excluded_and_what_is_beneath_them() {
    let (zfs, model) = kernel(tank());
    let taken = zfs
        .create_snapshots(&CreateSnapshotsArgs {
            snapshots: NewSnapshots::Tree(SnapshotTree {
                resource: "tank",
                name: "s",
                exclude: &["tank/b"],
            }),
            user_props: &[],
        })
        .unwrap();
    assert_eq!(taken, ["tank@s", "tank/a@s", "tank/v@s", "tank/a/x@s"]);
    let model = state(&model);
    let changes = model.changes();
    assert_eq!(changes.len(), 1);
    let (ioc, pool, sent) = &changes[0];
    assert_eq!((*ioc, pool.as_str()), (Ioc::Snapshot, "tank"));
    let mut sent = names(sent.lookup("snaps").unwrap());
    sent.sort();
    assert_eq!(sent, ["tank/a/x@s", "tank/a@s", "tank/v@s", "tank@s"]);
    let listed: Vec<&str> = model
        .sent
        .iter()
        .filter(|(ioc, ..)| *ioc == Ioc::DatasetListNext)
        .map(|(_, parent, _)| parent.as_str())
        .collect();
    assert!(!listed.contains(&"tank/v") && !listed.contains(&"tank/b"), "{listed:?}");
    assert_eq!(model.history(), ["p: zfs snapshot -r tank@s excluding tank/b"]);
}

#[test]
fn a_bad_name_a_second_snapshot_of_a_resource_and_a_name_in_another_pool_are_refused_before_anything_is_sent() {
    let (zfs, model) = kernel(tank());
    let create = |names: &[&str]| {
        zfs.create_snapshots(&CreateSnapshotsArgs {
            snapshots: NewSnapshots::Named(names),
            user_props: &[],
        })
    };
    assert_eq!(
        named_refusal(create(&["tank/a@b%c"])),
        (
            "tank/a@b%c".to_owned(),
            ResourceRefusal::BadName(NameError::ReservedPercent)
        )
    );
    let twice = create(&["tank/a@x", "tank/b@x", "tank/a@y"]);
    assert_eq!(twice.as_ref().err().and_then(Error::errno), Some(Errno::EXDEV));
    assert_eq!(
        named_refusal(twice),
        (
            "tank/a@y".to_owned(),
            ResourceRefusal::SameResource("tank/a@x".to_owned())
        )
    );
    assert_eq!(
        named_refusal(create(&["tank@x", "other/fs@x"])),
        ("other/fs@x".to_owned(), ResourceRefusal::OtherPool("tank@x".to_owned()))
    );
    assert!(state(&model).sent.is_empty());
}

#[test]
fn a_new_snapshot_takes_only_user_properties_which_go_with_it_and_into_the_history() {
    let (zfs, model) = kernel(tank());
    let create = |user_props: &[(&str, &str)]| {
        zfs.create_snapshots(&CreateSnapshotsArgs {
            snapshots: NewSnapshots::Named(&["tank/a@s"]),
            user_props,
        })
    };
    let reason = |result: Result<Vec<String>, Error>| match result {
        Err(Error::PropertyRefused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        reason(create(&[("compression", "lz4")])),
        PropertyRefusal::NotFor(ZfsType::Snapshot)
    );
    assert_eq!(reason(create(&[("nocolon", "x")])), PropertyRefusal::Unknown);
    assert!(state(&model).sent.is_empty());
    create(&[("user:a", "1")]).unwrap();
    let model = state(&model);
    let changes = model.changes();
    let props: &NvList = changes[0].2.lookup("props").unwrap();
    assert_eq!(props.lookup::<&str>("user:a").unwrap(), "1");
    assert_eq!(
        model.history(),
        [r#"p: zfs snapshot tank/a@s with user properties: {"user:a":"1"}"#]
    );
}

#[test]
fn a_tree_whose_top_is_excluded_takes_nothing_and_neither_sends_nor_logs() {
    let (zfs, model) = kernel(tank());
    let taken = zfs
        .create_snapshots(&CreateSnapshotsArgs {
            snapshots: NewSnapshots::Tree(SnapshotTree {
                resource: "tank/a",
                name: "s",
                exclude: &["tank/a"],
            }),
            user_props: &[],
        })
        .unwrap();
    assert!(taken.is_empty());
    assert!(state(&model).sent.is_empty());
}
