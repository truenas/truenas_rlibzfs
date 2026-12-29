// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_rlibzfs::Errno;
use truenas_zfs_ioctl::testing::fake;

use super::*;
use crate::error::rlibzfs_code;
use crate::testing::{last, text};

fn opened(args: &OpenArgs<'_>) -> rlibzfs {
    rlibzfs::new(Zfs::from_device(fake(|_, _, _, _| Err(Errno::ENODEV)), args).unwrap())
}

fn prefix(handle: &rlibzfs) -> Option<&str> {
    text(unsafe { rlibzfs_history_prefix(handle) })
}

#[test]
fn a_handle_tells_the_prefix_that_it_logs_or_null_when_it_logs_nothing() {
    let own = OpenArgs {
        history_prefix: Some("mine: "),
    };
    let none = OpenArgs { history_prefix: None };
    assert_eq!(prefix(&opened(&OpenArgs::default())), Some("truenas-rlibzfs: "));
    assert_eq!(prefix(&opened(&own)), Some("mine: "));
    assert_eq!(prefix(&opened(&none)), None);
}

#[test]
fn a_handle_tells_the_release_of_the_module() {
    let handle = opened(&OpenArgs::default());
    let version = unsafe { &*rlibzfs_version(&handle) };
    let release = text(version.release).unwrap();
    let shown = format!("{}.{}.{}-{release}", version.major, version.minor, version.patch);
    assert_eq!(shown, handle.zfs.version().to_string());
}

#[test]
fn a_null_handle_is_refused() {
    assert!(unsafe { rlibzfs_version(std::ptr::null()) }.is_null());
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_CALL_ARGUMENT);
    assert_eq!(text(last().subject), Some("zfs"));
}
