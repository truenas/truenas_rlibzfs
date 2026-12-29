// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};
use truenas_rlibzfs::Errno;
use truenas_rlibzfs::truenas_nvpair::{NvList, NvValue};
use truenas_rlibzfs::truenas_zfs_ioctl::Ioc;

use super::*;
use crate::resource::rlibzfs_resources_read;
use crate::testing::{errno, kernel, slice, zeroed};

#[test]
fn a_bookmark_without_redaction_differs_from_one_that_redacts_with_nothing() {
    let read = |redact_snaps, redact_complete, check: fn(&rlibzfs_bookmark)| {
        let bookmark = Bookmark {
            redact_snaps,
            redact_complete,
            ..Bookmark::default()
        };
        check(&bookmark.give(&mut Arena::default()));
    };
    read(None, None, |bookmark| {
        assert!(bookmark.redact_snaps.is_null());
        assert_eq!(bookmark.redact_complete, rlibzfs_tristate::RLIBZFS_UNSET);
    });
    read(Some(vec![]), Some(false), |bookmark| {
        assert!(!bookmark.redact_snaps.is_null() && bookmark.num_redact_snaps == 0);
        assert_eq!(bookmark.redact_complete, rlibzfs_tristate::RLIBZFS_NO);
    });
    read(Some(vec![7]), Some(true), |bookmark| {
        assert_eq!(slice(bookmark.redact_snaps, bookmark.num_redact_snaps), [7]);
        assert_eq!(bookmark.redact_complete, rlibzfs_tristate::RLIBZFS_YES);
    });
}

#[test]
fn a_bound_of_zero_does_not_bound_the_snapshots() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&sent);
    let zfs = kernel(move |ioc, _, src, _| {
        if ioc == Ioc::SnapshotListNext {
            let list = if src.is_empty() {
                NvList::new()
            } else {
                NvList::unpack(src).unwrap()
            };
            let bounds: Vec<_> = list
                .iter()
                .map(|pair| (pair.name_str().unwrap().to_owned(), pair.value().clone()))
                .collect();
            log.lock().unwrap().push(bounds);
        }
        Err(Errno::ESRCH)
    });
    for max_txg in [0, 5] {
        let args = rlibzfs_snapshots_args {
            resource: c"tank/a".as_ptr(),
            max_txg,
            ..zeroed()
        };
        let list = unsafe { rlibzfs_snapshots(&raw const zfs, &raw const args) };
        assert!(unsafe { rlibzfs_resources_read(list) }.is_null());
        assert_eq!(errno(), 0);
        unsafe { crate::resource::rlibzfs_resources_close(list) };
    }
    let bound = ("snap_iter_max_txg".to_owned(), NvValue::Uint64(5));
    assert_eq!(*sent.lock().unwrap(), [vec![], vec![bound]]);
}
