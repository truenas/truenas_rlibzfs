// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::testing::{on_the_heap, slice, text};

#[test]
fn what_an_arena_holds_stays_whole_and_aligned_as_it_grows() {
    struct Row {
        number: *const u64,
        text: *const c_char,
        large: *const u32,
    }
    let owned = Owned::new(|arena| {
        (0..100)
            .map(|i: u32| Row {
                number: arena.array(vec![u64::from(i); 3]),
                text: arena.text(i.to_string().as_bytes()),
                large: arena.array(vec![i; 300]),
            })
            .collect::<Vec<_>>()
    });
    for (i, row) in (0..).zip(unsafe { &*owned.as_ptr() }) {
        assert!(row.number.is_aligned() && row.large.is_aligned());
        assert_eq!(slice(row.number, 3), [u64::from(i); 3]);
        assert_eq!(text(row.text), Some(i.to_string().as_str()));
        assert!(slice(row.large, 300).iter().all(|&n| n == i));
    }
}

#[test]
fn an_empty_array_is_null() {
    assert!(Arena::default().array(Vec::<u64>::new()).is_null());
}

#[test]
fn a_string_is_freed_whole_after_c_wrote_into_it() {
    let string = super::text(b"tank/a");
    assert_eq!(text(string), Some("tank/a"));
    let freed = on_the_heap(b"ank/a\0", || unsafe {
        string.write(0);
        rlibzfs_free(string.cast());
    });
    assert!(freed);
}
