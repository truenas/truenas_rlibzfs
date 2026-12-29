// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_rlibzfs::Errno;

use super::*;
use crate::error::rlibzfs_code;
use crate::testing::{errno, last, text, texts};

#[test]
fn a_panic_becomes_an_error_that_quotes_it() {
    let thing = String::from("thing");
    assert_eq!(status(|| panic!("no such {thing}")), -1);
    assert_eq!(errno(), Errno::EIO.0);
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_CALL_BUG);
    assert_eq!(text(last().text), Some("the library has a bug: no such thing"));
    status(|| panic!("plain"));
    assert_eq!(text(last().text), Some("the library has a bug: plain"));
}

#[test]
fn only_nothing_to_return_clears_errno() {
    let mut value = 7;
    set_errno(Errno::EIO.0);
    assert!(!pointer(|| Ok(Some(&raw mut value))).is_null());
    assert_eq!(errno(), Errno::EIO.0);
    assert!(pointer::<u8>(|| Ok(None)).is_null());
    assert_eq!(errno(), 0);
    assert!(pointer::<u8>(|| Err(Fail::argument("is odd"))).is_null());
    assert_eq!(errno(), Errno::EINVAL.0);
}

#[test]
fn a_report_is_null_after_a_failure_and_can_be_left_out() {
    let mut place = ptr::null_mut();
    let done = || Ok(vec!["tank/a".to_owned()]);
    assert_eq!(unsafe { report(&raw mut place, done) }, 0);
    let names = unsafe { &*place };
    assert_eq!(texts(names.items, names.count), ["tank/a"]);
    let freed = place;
    assert_eq!(
        unsafe { report::<Vec<String>>(&raw mut place, || Err(Fail::argument("is odd"))) },
        -1
    );
    assert!(place.is_null());
    assert_eq!(unsafe { report(ptr::null_mut(), done) }, 0);
    unsafe { block::rlibzfs_free(freed.cast()) };
}

#[test]
fn a_thread_does_not_see_the_error_of_another() {
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_NONE);
    status(|| Err(Fail::argument("is odd").at("devices")));
    let other = std::thread::spawn(|| last().code).join().unwrap();
    assert_eq!(other, rlibzfs_code::RLIBZFS_E_NONE);
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_CALL_ARGUMENT);
}

#[test]
fn a_bad_part_of_an_argument_is_named_by_its_place() {
    let fail = Fail::argument("is not UTF-8")
        .at("path")
        .at("[3]")
        .at("devices")
        .at("vdevs");
    status(|| Err(fail));
    assert_eq!(text(last().subject), Some("vdevs.devices[3].path"));
    assert_eq!(text(last().text), Some("argument vdevs.devices[3].path is not UTF-8"));
}
