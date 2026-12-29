// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_rlibzfs::VdevState;

use super::*;
use crate::testing::{errno, slice, text};

#[test]
fn what_is_absent_has_a_value_that_nothing_present_has() {
    let arena = &mut Arena::default();
    assert_eq!(None::<u64>.give(arena), RLIBZFS_NONE);
    assert!(None::<f64>.give(arena) < 0.0);
    assert_eq!(text(None::<String>.give(arena)), None);
    assert_eq!(text(Some(String::new()).give(arena)), Some(""));
}

fn unpacked(list: &rlibzfs_nvlist) -> NvList {
    NvList::unpack(slice(list.bytes.cast(), list.size)).unwrap()
}

#[test]
fn a_packed_list_reads_back_and_one_that_cannot_be_packed_is_left_out() {
    let arena = &mut Arena::default();
    let mut list = NvList::new();
    list.push("number", 7u64).unwrap();
    assert_eq!(unpacked(&list.give(arena)), list);
    assert_eq!(unpacked(&NvList::new().give(arena)), NvList::new());
    for _ in 0..25 {
        let mut outer = NvList::new();
        outer.push("inner", list).unwrap();
        list = outer;
    }
    for none in [Some(list).give(arena), None::<NvList>.give(arena)] {
        assert!(none.bytes.is_null());
        assert_eq!(none.size, 0);
    }
}

#[test]
fn a_number_that_an_enum_does_not_list_has_no_name_and_is_no_error() {
    static NAMES: Names = Names::new(|| names_of(VdevState::name));
    #[repr(C)]
    #[derive(Clone, Copy)]
    enum Any {
        Zero = 0,
    }
    let name = |number| text(unsafe { name(&NAMES, state::<Any>(number)) });
    assert_eq!(name(Any::Zero as u32), Some("UNKNOWN"));
    assert_eq!(name(7), Some("ONLINE"));
    assert_eq!(name(8), None);
    assert_eq!(errno(), 0);
}
