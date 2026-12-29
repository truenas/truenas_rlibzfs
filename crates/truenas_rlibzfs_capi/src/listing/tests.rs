// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_rlibzfs::{Errno, UserSpace};

use super::*;
use crate::call::pointer;
use crate::error::rlibzfs_code;
use crate::testing::{errno, kernel, last};

fn space(xid: u32) -> UserSpace {
    UserSpace {
        domain: String::new(),
        xid,
        value: 1,
    }
}

#[test]
fn reading_goes_on_after_an_item_that_failed_and_the_end_clears_errno() {
    let zfs = kernel(|_, _, _, _| Err(Errno::EIO));
    let items = [Ok(space(1)), Err(Error::NoSuchPool("tank".into())), Ok(space(2))];
    let mut list = unsafe { Listing::open(&raw const zfs, |_| Ok(items.into_iter())) }.unwrap();
    let mut read = || {
        let item = pointer(|| list.read());
        (!item.is_null()).then(|| unsafe { (*item).xid })
    };
    assert_eq!(read(), Some(1));
    assert_eq!(read(), None);
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_POOL_NOT_FOUND);
    assert_eq!(errno(), last().errnum);
    assert_eq!(read(), Some(2));
    assert_eq!(read(), None);
    assert_eq!(errno(), 0);
}

#[test]
fn a_listing_keeps_the_library_that_its_closed_handle_opened() {
    let zfs = kernel(|_, _, _, _| Err(Errno::EIO));
    let library = Arc::downgrade(&zfs.zfs);
    let open = |zfs: &'static Zfs| Ok(std::iter::from_fn(|| Some(Ok(space(zfs.version().major)))));
    let mut list = unsafe { Listing::open(&raw const zfs, open) }.unwrap();
    drop(zfs);
    let item = list.read().unwrap().unwrap();
    assert_eq!(unsafe { (*item).xid }, 2);
    assert!(library.upgrade().is_some());
    drop(list);
    assert!(library.upgrade().is_none());
}
