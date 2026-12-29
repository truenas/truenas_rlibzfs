// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_rlibzfs::Errno;
use truenas_rlibzfs::truenas_zfs_ioctl::{Ioc, UserAccount};
use truenas_zfs_ioctl::testing::put_user_accounts;

use super::*;
use crate::testing::{errno, kernel, slice, text};

#[test]
fn figures_read_many_at_a_time_lose_none_before_an_error_nor_the_error_and_come_in_parts() {
    let zfs = kernel(|ioc, cmd, _, dst| {
        assert_eq!(ioc, Ioc::UserspaceMany);
        let start = u32::try_from(cmd.zc_cookie).unwrap();
        if start == 1800 {
            return Err(Errno::EIO);
        }
        let account = |rid| UserAccount {
            domain: format!("S-1-5-{rid}"),
            rid,
            space: u64::from(rid) * 2,
        };
        put_user_accounts(cmd, dst, &(start..start + 600).map(account).collect::<Vec<_>>());
        cmd.zc_cookie += 600;
        Ok(())
    });
    let args = rlibzfs_user_space_args {
        resource: c"tank/fs".as_ptr(),
        quota_type: MaybeUninit::new(rlibzfs_user_quota_type::RLIBZFS_USER_USED),
    };
    let list = unsafe { rlibzfs_user_space(&raw const zfs, &raw const args) };
    let xid = |item: &rlibzfs_user_space| {
        assert_eq!(text(item.domain), Some(format!("S-1-5-{}", item.xid).as_str()));
        assert_eq!(item.value, u64::from(item.xid) * 2);
        item.xid
    };
    let one = || unsafe { rlibzfs_user_spaces_read(list).as_ref() }.map(xid);
    let many = || {
        let mut count = usize::MAX;
        let items = unsafe { rlibzfs_user_spaces_read_many(list, &raw mut count) };
        assert_eq!(items.is_null(), count == 0);
        slice(items, count).iter().map(xid).collect::<Vec<_>>()
    };
    assert_eq!(one(), Some(0));
    assert_eq!(many(), Vec::from_iter(1..1001));
    assert_eq!(one(), Some(1001));
    assert_eq!(many(), Vec::from_iter(1002..1800));
    assert_eq!((one(), errno()), (None, Errno::EIO.0));
    assert_eq!((many(), errno()), (Vec::new(), 0));
    unsafe { rlibzfs_user_spaces_close(list) };
}
