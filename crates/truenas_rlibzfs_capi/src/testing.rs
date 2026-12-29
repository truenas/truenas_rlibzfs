// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! What the tests of every module use to call the library as C does.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ffi::{CStr, c_char, c_int};
use std::fmt::Debug;
use std::mem::MaybeUninit;

use truenas_rlibzfs::truenas_nvpair::{NvList, NvValue};
use truenas_rlibzfs::truenas_zfs_ioctl::Ioc;
use truenas_rlibzfs::{Errno, OpenArgs, Zfs};
use truenas_zfs_ioctl::testing::{ZfsCmd, fake};

use crate::call::{Fail, errno_place, rlibzfs_last_error};
use crate::error::rlibzfs_error;
use crate::give::Numbered;
use crate::handle::rlibzfs;

/// A handle on a fake kernel that answers as `f` does.
pub(crate) fn kernel(
    f: impl Fn(Ioc, &mut ZfsCmd, &[u8], &mut [u8]) -> Result<(), Errno> + Send + Sync + 'static,
) -> rlibzfs {
    let args = OpenArgs { history_prefix: None };
    rlibzfs::new(Zfs::from_device(fake(f), &args).unwrap())
}

/// A property as the kernel lists it.
pub(crate) fn entry(value: impl Into<NvValue>, source: Option<&str>) -> NvList {
    let mut entry = NvList::new();
    entry.push("value", value).unwrap();
    if let Some(source) = source {
        entry.push_string("source", source).unwrap();
    }
    entry
}

pub(crate) fn text<'a>(text: *const c_char) -> Option<&'a str> {
    (!text.is_null()).then(|| unsafe { CStr::from_ptr(text) }.to_str().unwrap())
}

pub(crate) fn slice<'a, T>(items: *const T, count: usize) -> &'a [T] {
    match count {
        0 => &[],
        count => unsafe { std::slice::from_raw_parts(items, count) },
    }
}

pub(crate) fn texts<'a>(names: *const *const c_char, count: usize) -> Vec<&'a str> {
    slice(names, count).iter().map(|&name| text(name).unwrap()).collect()
}

/// Checks that each state of an enum has the kernel's number in C.
pub(crate) fn numbers<T: Numbered + Debug>(code: impl Fn(T) -> u64) {
    for &(state, number) in T::VALUES {
        assert_eq!(u64::from(number), code(state), "{state:?}");
    }
}

/// A struct of arguments that sets nothing.
pub(crate) fn zeroed<T: Copy>() -> T {
    unsafe { MaybeUninit::zeroed().assume_init() }
}

/// Checks what became of a struct whose fields are private to the library.
pub(crate) fn same(taken: impl Debug, expected: impl Debug) {
    assert_eq!(format!("{taken:?}"), format!("{expected:?}"));
}

/// Which argument was refused, and why.
pub(crate) fn refusal<T>(taken: Result<T, Fail>) -> String {
    match taken {
        Err(Fail::Argument { name, why }) => format!("{name} {why}"),
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("taken"),
    }
}

pub(crate) fn last<'a>() -> &'a rlibzfs_error {
    unsafe { &*rlibzfs_last_error() }
}

pub(crate) fn errno() -> c_int {
    unsafe { *errno_place() }
}

thread_local! {
    static WATCHED: Cell<&'static [u8]> = const { Cell::new(&[]) };
    static SEEN: Cell<bool> = const { Cell::new(false) };
}

struct Watching;

unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let watched = WATCHED.try_with(Cell::get).unwrap_or_default();
        if !watched.is_empty() {
            let block = unsafe { std::slice::from_raw_parts(ptr, layout.size()) };
            if block.windows(watched.len()).any(|window| window == watched) {
                let _ = SEEN.try_with(|seen| seen.set(true));
            }
        }
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Watching = Watching;

/// Whether a heap block that the thread freed during the call held the bytes.
pub(crate) fn on_the_heap(bytes: &'static [u8], call: impl FnOnce()) -> bool {
    SEEN.set(false);
    WATCHED.set(bytes);
    call();
    WATCHED.set(&[]);
    SEEN.get()
}
