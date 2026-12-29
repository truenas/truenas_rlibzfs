// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! The memory of the structs that C gets.

use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::any::Any;
use std::ffi::{c_char, c_void};
use std::fmt;
use std::mem::offset_of;
use std::ptr::{self, NonNull};

/// The strings and arrays that a struct points to, which are freed together.
#[derive(Debug, Default)]
pub(crate) struct Arena {
    chunks: Vec<(NonNull<u8>, Layout)>,
    /// How much of the last chunk is in use.
    used: usize,
    kept: Vec<Box<dyn Any>>,
}

const FIRST_CHUNK: usize = 1024;
const ALIGN: usize = 16;

impl Arena {
    fn reserve(&mut self, layout: Layout) -> NonNull<u8> {
        assert!(layout.align() <= ALIGN);
        if let Some(&(chunk, size)) = self.chunks.last() {
            let start = self.used.next_multiple_of(layout.align());
            if start.checked_add(layout.size()).is_some_and(|end| end <= size.size()) {
                self.used = start + layout.size();
                // SAFETY: the bytes from `start` to `used` are inside the chunk.
                return unsafe { chunk.add(start) };
            }
        }
        let size = layout.size().max(FIRST_CHUNK << self.chunks.len().min(10));
        let chunk = Layout::from_size_align(size, ALIGN).expect("a size that a slice in memory has");
        // SAFETY: the size is not zero.
        let Some(memory) = NonNull::new(unsafe { alloc(chunk) }) else {
            handle_alloc_error(chunk);
        };
        self.chunks.push((memory, chunk));
        self.used = layout.size();
        memory
    }

    fn copy<T>(&mut self, items: &[T]) -> *const T {
        const { assert!(!std::mem::needs_drop::<T>()) };
        let memory = self.reserve(Layout::for_value(items)).cast::<T>();
        // SAFETY: the memory has room for the items and their alignment, nothing else points to it yet, and a type
        // that needs no drop can be copied out of a slice whose items are then forgotten.
        unsafe { ptr::copy_nonoverlapping(items.as_ptr(), memory.as_ptr(), items.len()) };
        memory.as_ptr()
    }

    /// A struct of its own.
    pub(crate) fn one<T>(&mut self, value: T) -> *const T {
        self.copy(&[value])
    }

    /// An array, NULL when it is empty.
    pub(crate) fn array<T>(&mut self, items: Vec<T>) -> *const T {
        match items.is_empty() {
            true => ptr::null(),
            false => self.copy(&items),
        }
    }

    /// Keeps an object of the library's until the struct is freed.
    pub(crate) fn keep(&mut self, object: impl Any) {
        self.kept.push(Box::new(object));
    }

    /// A string of the bytes, which C reads up to their first NUL.
    pub(crate) fn text(&mut self, bytes: &[u8]) -> *const c_char {
        let mut text = Vec::with_capacity(bytes.len() + 1);
        text.extend_from_slice(bytes);
        text.push(0);
        self.copy(&text).cast()
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        for (chunk, layout) in self.chunks.drain(..) {
            // SAFETY: the chunk came from `alloc` with this layout, and what points into it goes with it.
            unsafe { dealloc(chunk.as_ptr(), layout) };
        }
    }
}

/// What lies in front of everything that C gets a pointer to.
#[repr(C, align(16))]
struct Head {
    /// Frees the whole block, or is `None` for a struct that is not C's to free.
    free: Option<unsafe fn(NonNull<Head>)>,
    mark: u64,
    /// The size of a string with its NUL.
    size: usize,
}

/// Tells a pointer of this library from others that C passes to `rlibzfs_free()` by mistake.
const MARK: u64 = u64::from_le_bytes(*b"rlibzfsb");

#[repr(C)]
struct Block<T> {
    head: Head,
    value: T,
    arena: Arena,
}

/// A struct for C with all that it points to.
pub(crate) struct Owned<T> {
    block: NonNull<Block<T>>,
}

impl<T> Owned<T> {
    pub(crate) fn new(build: impl FnOnce(&mut Arena) -> T) -> Self {
        const { assert!(offset_of!(Block<T>, value) == size_of::<Head>()) };
        let mut arena = Arena::default();
        let value = build(&mut arena);
        let head = Head {
            free: None,
            mark: MARK,
            size: 0,
        };
        let block = Box::into_raw(Box::new(Block { head, value, arena }));
        // SAFETY: a box is not NULL.
        let block = unsafe { NonNull::new_unchecked(block) };
        Self { block }
    }

    /// The struct, which lasts as long as `self`.
    pub(crate) fn as_ptr(&self) -> *const T {
        // SAFETY: the block is alive.
        unsafe { &raw const (*self.block.as_ptr()).value }
    }

    /// The struct, which C frees with `rlibzfs_free()`.
    pub(crate) fn into_raw(self) -> *mut T {
        let block = self.block.as_ptr();
        std::mem::forget(self);
        // SAFETY: the block is alive, and nothing else holds it any more.
        unsafe {
            (*block).head.free = Some(free::<T>);
            &raw mut (*block).value
        }
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // SAFETY: the block came from a box, and only `into_raw` gives it away, which forgets `self`.
        drop(unsafe { Box::from_raw(self.block.as_ptr()) });
    }
}

impl<T> fmt::Debug for Owned<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.as_ptr().fmt(f)
    }
}

/// # Safety
///
/// `head` is that of a `Block<T>` that `Owned::into_raw` gave away and that is not freed yet.
unsafe fn free<T>(head: NonNull<Head>) {
    // SAFETY: the caller says so, and the head lies at the start of the block.
    drop(unsafe { Box::from_raw(head.cast::<Block<T>>().as_ptr()) });
}

fn text_layout(size: usize) -> Layout {
    let (layout, start) = Layout::new::<Head>()
        .extend(Layout::array::<u8>(size).expect("a size that a string in memory has"))
        .expect("a size that a string in memory has");
    assert_eq!(start, size_of::<Head>());
    layout
}

/// A string of the bytes, which C frees with `rlibzfs_free()` and reads up to its first NUL.
pub(crate) fn text(bytes: &[u8]) -> *mut c_char {
    let size = bytes.len() + 1;
    let layout = text_layout(size);
    // SAFETY: the size is not zero.
    let Some(head) = NonNull::new(unsafe { alloc(layout) }) else {
        handle_alloc_error(layout);
    };
    // SAFETY: the memory has room for the head and then for the bytes and their NUL, and is aligned for the head.
    unsafe {
        head.cast::<Head>().write(Head {
            free: Some(free_text),
            mark: MARK,
            size,
        });
        let start = head.add(size_of::<Head>());
        ptr::copy_nonoverlapping(bytes.as_ptr(), start.as_ptr(), bytes.len());
        start.add(bytes.len()).write(0);
        start.as_ptr().cast()
    }
}

/// # Safety
///
/// `head` is that of a string that `text` made and that is not freed yet.
unsafe fn free_text(head: NonNull<Head>) {
    // SAFETY: the caller says so, and `text` allocated the string with this layout.
    unsafe { dealloc(head.cast().as_ptr(), text_layout((*head.as_ptr()).size)) };
}

/// Frees what a call returned, with all that it points to. NULL is ignored.
///
/// It takes only a pointer that the header does not declare `const`. It ends the program for a listing's item, or for
/// a pointer that it can tell is not from this library, as `free()` does for one that is not from `malloc()`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_free(result: *mut c_void) {
    let Some(value) = NonNull::new(result) else {
        return;
    };
    // SAFETY: the caller passes what a call returned, which has a head in front of it.
    unsafe {
        let head = value.byte_sub(size_of::<Head>()).cast::<Head>();
        let free = match (*head.as_ptr()).mark {
            MARK => (*head.as_ptr()).free.take(),
            _ => None,
        };
        let Some(free) = free else {
            eprintln!("rlibzfs_free(): {value:p} is not a result that can be freed");
            std::process::abort();
        };
        (*head.as_ptr()).mark = 0;
        free(head);
    }
}

#[cfg(test)]
mod tests;
