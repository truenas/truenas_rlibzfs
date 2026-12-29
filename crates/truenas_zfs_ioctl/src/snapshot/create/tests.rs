// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::error::Errno;
use crate::testing::{Sent, fake, put_nvlist, recording};

fn kernel(errors: Option<NvList>) -> (ZfsDevice, Sent) {
    recording(move |_, cmd, dst| match &errors {
        Some(errors) => {
            put_nvlist(cmd, dst, errors)?;
            Err(Errno::EEXIST)
        }
        None => put_nvlist(cmd, dst, &NvList::new()),
    })
}

fn set(names: &[&str]) -> NvValue {
    let mut set = NvList::new();
    for name in names {
        set.push(name, NvValue::Boolean).unwrap();
    }
    NvValue::Nvlist(set)
}

#[test]
fn snapshots_go_to_the_pool_of_the_first_as_a_set_of_names() {
    let (dev, sent) = kernel(None);
    let snapshots = ["tank@s", "tank/a@s"];
    let mut props = NvList::new();
    props.push_string("user:note", "x").unwrap();
    dev.snapshot(&SnapshotArgs {
        snapshots: &snapshots,
        props: Some(&props),
    })
    .unwrap();
    let (ioc, pool, list) = sent.lock().unwrap().pop().unwrap();
    assert_eq!((ioc, pool.as_str()), (Ioc::Snapshot, "tank"));
    assert_eq!(list.get("snaps"), Some(&set(&snapshots)));
    assert_eq!(list.get("props"), Some(&NvValue::Nvlist(props)));
}

#[test]
fn an_empty_list_of_snapshots_or_holds_is_not_sent_to_be_refused_for_its_empty_pool_name() {
    let dev = fake(|ioc, _, _, _| panic!("{ioc:?} sent"));
    dev.snapshot(&SnapshotArgs::default()).unwrap();
    dev.destroy_snapshots(&DestroySnapshotsArgs::default()).unwrap();
    dev.destroy_bookmarks(&crate::DestroyBookmarksArgs::default()).unwrap();
    assert!(dev.hold(&crate::HoldArgs::default()).unwrap().is_empty());
    assert!(dev.release(&crate::ReleaseArgs::default()).unwrap().is_empty());
}

#[test]
fn a_failed_snapshot_names_each_one_and_counts_those_the_kernel_left_out() {
    let mut errors = NvList::new();
    errors.push("tank/a@s", Errno::EEXIST.0).unwrap();
    errors.push("N_MORE_ERRORS", 3i32).unwrap();
    let (dev, _) = kernel(Some(errors));
    let err = dev
        .snapshot(&SnapshotArgs {
            snapshots: &["tank/a@s"],
            props: None,
        })
        .unwrap_err();
    let Error::ItemsFailed {
        ioc: Ioc::Snapshot,
        errno: Errno::EEXIST,
        failed,
        more: 3,
    } = &err
    else {
        panic!("{err:?}");
    };
    assert_eq!(failed, &[("tank/a@s".to_owned(), Errno::EEXIST)]);
}

#[test]
fn a_destroy_of_snapshots_sends_defer_only_when_asked() {
    let (dev, sent) = kernel(None);
    for defer in [false, true] {
        dev.destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: &["pool/fs@a", "pool/fs@b"],
            defer,
        })
        .unwrap();
        let (ioc, pool, list) = sent.lock().unwrap().pop().unwrap();
        assert_eq!((ioc, pool.as_str()), (Ioc::DestroySnaps, "pool"));
        assert_eq!(list.get("snaps"), Some(&set(&["pool/fs@a", "pool/fs@b"])));
        assert_eq!(list.get("defer"), defer.then_some(&NvValue::Boolean));
    }
}

#[test]
fn bookmarks_go_to_the_pool_of_the_first_as_a_set_and_a_failure_names_each_one_that_failed() {
    let bookmarks = ["tank/a#b", "tank#c"];
    let (dev, sent) = kernel(None);
    dev.destroy_bookmarks(&crate::DestroyBookmarksArgs { bookmarks: &bookmarks })
        .unwrap();
    let (ioc, pool, list) = sent.lock().unwrap().pop().unwrap();
    assert_eq!((ioc, pool.as_str()), (Ioc::DestroyBookmarks, "tank"));
    assert_eq!(NvValue::Nvlist(list), set(&bookmarks));
    let mut errors = NvList::new();
    errors.push("tank/a#b", Errno::EBUSY.0).unwrap();
    let (dev, _) = kernel(Some(errors));
    let err = dev
        .destroy_bookmarks(&crate::DestroyBookmarksArgs { bookmarks: &bookmarks })
        .unwrap_err();
    let Error::ItemsFailed { failed, .. } = &err else {
        panic!("{err:?}");
    };
    assert_eq!(failed, &[("tank/a#b".to_owned(), Errno::EBUSY)]);
}
