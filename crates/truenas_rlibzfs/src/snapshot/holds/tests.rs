// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::Ioc;
use truenas_zfs_ioctl::testing::put_nvlist;

use super::*;
use crate::snapshot::model::{Model, kernel, state};
use crate::snapshot::select::SnapshotTree;

fn snapshots() -> Model {
    Model::new(&[("tank", 1), ("tank/a", 2), ("tank/a@s", 3), ("tank/b", 4)], &[])
}

#[test]
fn a_tag_of_256_bytes_is_refused_before_the_kernel_can_take_it_and_wedge_the_pool() {
    let (zfs, model) = kernel(snapshots());
    let tag = "t".repeat(256);
    let args = HoldSnapshotsArgs {
        snapshots: Snapshots::Named(&["tank/a@s"]),
        tag: &tag,
    };
    let Err(Error::ResourceRefused { resource, reason }) = zfs.hold_snapshots(&args) else {
        panic!("held");
    };
    assert_eq!((resource.as_str(), reason), ("tank/a@s", ResourceRefusal::TagTooLong));
    assert!(state(&model).changes().is_empty());
    zfs.hold_snapshots(&HoldSnapshotsArgs {
        tag: &tag[..255],
        ..args
    })
    .unwrap();
    assert_eq!(state(&model).changes()[0].0, Ioc::Hold);
}

#[test]
fn only_a_temporary_hold_is_tied_to_a_cleanup_descriptor_and_it_logs_nothing() {
    let (zfs, model) = kernel(snapshots());
    let args = HoldSnapshotsArgs {
        snapshots: Snapshots::Named(&["tank/a@s", "tank/b@s"]),
        tag: "keep",
    };
    let holds = zfs.hold_snapshots_temporarily(&args).unwrap();
    assert_eq!(holds.skipped(), ["tank/b@s"]);
    assert_eq!(
        zfs.hold_snapshots(&HoldSnapshotsArgs { tag: "kept", ..args }).unwrap(),
        ["tank/b@s"]
    );
    let model = state(&model);
    let cleanup: Vec<bool> = model
        .changes()
        .iter()
        .map(|(_, _, sent)| sent.contains("cleanup_fd"))
        .collect();
    assert_eq!(cleanup, [true, false]);
    assert_eq!(model.history(), ["p: zfs hold kept tank/a@s tank/b@s"]);
}

#[test]
fn a_hold_of_snapshots_that_all_are_missing_holds_nothing_and_logs_nothing() {
    let (zfs, model) = kernel(snapshots());
    let skipped = zfs
        .hold_snapshots(&HoldSnapshotsArgs {
            snapshots: Snapshots::Named(&["tank/b@s"]),
            tag: "keep",
        })
        .unwrap();
    assert_eq!(skipped, ["tank/b@s"]);
    assert!(state(&model).history().is_empty());
}

fn held() -> Model {
    let mut model = snapshots();
    model.resources.insert("tank@s".to_owned(), (2, 5));
    for (snapshot, tag) in [("tank/a@s", "a"), ("tank/a@s", "b"), ("tank@s", "c")] {
        model
            .holds
            .entry(snapshot.to_owned())
            .or_default()
            .insert(tag.to_owned(), 1);
    }
    model
}

#[test]
fn a_release_without_a_tag_releases_every_hold_of_each_snapshot_and_nothing_when_one_named_is_missing() {
    let (zfs, model) = kernel(held());
    let missing = zfs.release_holds(&ReleaseHoldsArgs {
        snapshots: Snapshots::Named(&["tank/a@s", "tank/b@s", "tank@s"]),
        tag: None,
    });
    assert_eq!(missing.unwrap_err().errno(), Some(Errno::ENOENT));
    assert!(state(&model).changes().is_empty());
    zfs.release_holds(&ReleaseHoldsArgs {
        snapshots: Snapshots::Named(&["tank/a@s", "tank@s"]),
        tag: None,
    })
    .unwrap();
    let model = state(&model);
    assert!(model.holds.values().all(BTreeMap::is_empty), "{:?}", model.holds);
    let changes = model.changes();
    let sent = &changes[0].2;
    let tags = |snapshot: &str| -> Vec<String> {
        let tags: &NvList = sent.lookup(snapshot).unwrap();
        tags.iter().map(|pair| pair.name_str().unwrap().to_owned()).collect()
    };
    assert_eq!(tags("tank/a@s"), ["a", "b"]);
    assert_eq!(tags("tank@s"), ["c"]);
    assert_eq!(model.history(), ["p: zfs release tank/a@s tank@s"]);
}

#[test]
fn a_release_of_a_tag_a_named_snapshot_lacks_releases_nothing_and_a_tree_passes_over_those_without_it() {
    let (zfs, model) = kernel(held());
    let release = |snapshots, tag| {
        zfs.release_holds(&ReleaseHoldsArgs {
            snapshots,
            tag: Some(tag),
        })
    };
    let Err(e) = release(Snapshots::Named(&["tank/a@s", "tank@s"]), "a") else {
        panic!("released");
    };
    assert_eq!(e.errno(), Some(Errno::ESRCH));
    assert!(
        matches!(&e, Error::ResourceRefused { resource, reason: ResourceRefusal::NoSuchHold(tag) }
            if resource == "tank@s" && tag == "a"),
        "{e:?}"
    );
    assert!(state(&model).changes().is_empty());
    let tree = Snapshots::Tree(SnapshotTree {
        resource: "tank",
        name: "s",
        exclude: &[],
    });
    let Err(e) = release(tree, "z") else {
        panic!("released");
    };
    assert!(
        matches!(&e, Error::ResourceRefused { resource, reason: ResourceRefusal::NoSuchHold(tag) }
            if resource == "tank@s" && tag == "z"),
        "{e:?}"
    );
    assert!(state(&model).changes().is_empty());
    release(tree, "a").unwrap();
    let model = state(&model);
    let changes = model.changes();
    assert_eq!(changes.len(), 1, "{changes:?}");
    let sent = &changes[0].2;
    assert_eq!(
        sent.iter().map(|pair| pair.name_str().unwrap()).collect::<Vec<_>>(),
        ["tank/a@s"]
    );
    assert_eq!(model.holds["tank/a@s"].keys().collect::<Vec<_>>(), ["b"]);
    assert_eq!(model.holds["tank@s"].keys().collect::<Vec<_>>(), ["c"]);
    assert_eq!(model.history(), ["p: zfs release -r a tank@s"]);
}

#[test]
fn a_release_of_holds_another_caller_released_first_logs_nothing() {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&lines);
    let zfs = Zfs::fake_logging(Some("p: "), move |ioc, cmd, src, dst| match ioc {
        Ioc::GetHolds => {
            let mut holds = NvList::new();
            holds.push("a", 1u64).unwrap();
            put_nvlist(cmd, dst, &holds)
        }
        Ioc::Release => {
            let mut skipped = NvList::new();
            skipped.push("tank/a@s#a", Errno::ENOENT.0).unwrap();
            put_nvlist(cmd, dst, &skipped)
        }
        Ioc::LogHistory => {
            seen.lock().unwrap().push(NvList::unpack(src).unwrap());
            put_nvlist(cmd, dst, &NvList::new())
        }
        _ => panic!("unexpected {ioc}"),
    });
    for tag in [Some("a"), None] {
        zfs.release_holds(&ReleaseHoldsArgs {
            snapshots: Snapshots::Named(&["tank/a@s"]),
            tag,
        })
        .unwrap();
    }
    assert!(lines.lock().unwrap().is_empty());
}
