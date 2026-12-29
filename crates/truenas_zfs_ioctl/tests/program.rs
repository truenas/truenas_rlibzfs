// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::testing::{fake, put_nvlist};
use truenas_zfs_ioctl::{ChannelProgramArgs, DEFAULT_INSTRUCTION_LIMIT};

struct Noting;

static ZEROED: AtomicUsize = AtomicUsize::new(0);
static PLAIN: AtomicUsize = AtomicUsize::new(0);

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Noting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        PLAIN.fetch_max(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ZEROED.fetch_max(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Noting = Noting;

#[test]
fn a_program_s_output_buffer_is_fresh_zeroed_pages_rather_than_memory_filled_with_zeroes() {
    const LIMIT: u64 = 64 << 20;
    let dev = fake(|_, cmd, _, dst| {
        let mut out = NvList::new();
        out.push("return", 1u64).unwrap();
        put_nvlist(cmd, dst, &out)
    });
    let arg = NvList::new();
    dev.channel_program(&ChannelProgramArgs {
        pool: "tank",
        program: "return 1",
        arg: &arg,
        sync: false,
        instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
        memory_limit: LIMIT,
    })
    .unwrap();
    assert_eq!(ZEROED.load(Ordering::Relaxed), LIMIT as usize);
    assert!(PLAIN.load(Ordering::Relaxed) < LIMIT as usize);
}
