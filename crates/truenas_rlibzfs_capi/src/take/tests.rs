// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::tables::rlibzfs_property_type;
use crate::testing::refusal;

fn holding<T>(byte: u8) -> MaybeUninit<T> {
    let mut value = MaybeUninit::<T>::zeroed();
    unsafe { value.as_mut_ptr().cast::<u8>().write(byte) };
    value
}

#[test]
fn a_bool_that_is_neither_true_nor_false_is_refused() {
    let taken = |byte| unsafe { holding::<bool>(byte).take() };
    assert!(taken(1).unwrap());
    assert_eq!(refusal(taken(2)), " is 2, which is neither true nor false");
}

#[test]
fn an_enum_that_is_not_given_or_not_listed_is_refused() {
    use truenas_rlibzfs::PropertyType;
    let taken = |byte| -> Result<PropertyType, Fail> { unsafe { holding::<rlibzfs_property_type>(byte).take() } };
    assert_eq!(taken(3).unwrap(), PropertyType::Index);
    assert_eq!(refusal(taken(0)), " is 0, which it cannot be");
    assert_eq!(refusal(taken(4)), " is 4, which it cannot be");
}

#[test]
fn a_name_that_is_missing_or_not_utf_8_is_refused() {
    let taken = |text: *const c_char| -> Result<&str, Fail> { unsafe { text.take() } };
    assert_eq!(taken(c"tank".as_ptr()).unwrap(), "tank");
    assert_eq!(refusal(taken(std::ptr::null())), " is not given");
    assert_eq!(refusal(taken(c"tank\xff".as_ptr())), " is not UTF-8");
}
