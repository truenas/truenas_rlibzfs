// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use common::Rng;
use truenas_nvpair::{EncodeError, NvList};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

fn count() {
    let _ = ALLOCATIONS.try_with(|n| n.set(n.get() + 1));
}

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const FILL: u8 = 0xa5;

fn lists() -> impl Iterator<Item = NvList> {
    (0..2000).map(|seed| Rng::new(seed).list(3))
}

#[test]
fn packing_into_a_buffer_writes_the_bytes_of_pack_native_padding_and_all_and_nothing_after() {
    for list in lists() {
        let packed = list.pack_native().unwrap();
        let mut out = vec![FILL; packed.len() + 16];
        assert_eq!(list.pack_native_into(&mut out), Ok(packed.len()));
        assert_eq!(out[..packed.len()], packed);
        assert!(out[packed.len()..].iter().all(|&b| b == FILL));
    }
}

#[test]
fn a_buffer_too_small_is_refused_before_anything_is_written_to_it() {
    for list in lists() {
        let size = list.packed_size().unwrap();
        let mut out = vec![FILL; size - 1];
        assert_eq!(
            list.pack_native_into(&mut out),
            Err(EncodeError::BufferTooSmall { needed: size })
        );
        assert!(out.iter().all(|&b| b == FILL));
    }
}

#[test]
fn packing_into_a_buffer_allocates_nothing_so_the_packed_list_is_nowhere_else() {
    for list in lists() {
        let mut out = vec![0; list.packed_size().unwrap()];
        let before = ALLOCATIONS.with(Cell::get);
        list.pack_native_into(&mut out).unwrap();
        assert_eq!(ALLOCATIONS.with(Cell::get), before);
    }
}
