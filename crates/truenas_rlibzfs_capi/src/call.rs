// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! What every call does around its own work: it catches a panic, keeps the error for `rlibzfs_last_error()` and sets
//! `errno`.

use std::cell::RefCell;
use std::ffi::{OsStr, c_char, c_int};
use std::os::unix::ffi::OsStrExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::{io, ptr};

use truenas_rlibzfs::Error;

use crate::block::{self, Owned};
use crate::error::{NO_ERROR, describe, rlibzfs_error};

/// Why a call failed.
#[derive(Debug)]
pub(crate) enum Fail {
    /// The library failed or refused it.
    Library(Error),
    /// A system call of this crate's own failed.
    System(io::Error),
    /// C gave an argument that cannot be used.
    Argument { name: String, why: String },
    /// The library panicked.
    Bug(String),
}

impl Fail {
    pub(crate) fn argument(why: impl Into<String>) -> Self {
        Self::Argument {
            name: String::new(),
            why: why.into(),
        }
    }

    /// Says which argument, or which part of one, cannot be used.
    pub(crate) fn at(self, place: &str) -> Self {
        match self {
            Self::Argument { name, why } => {
                let dot = if name.is_empty() || name.starts_with('[') {
                    ""
                } else {
                    "."
                };
                Self::Argument {
                    name: format!("{place}{dot}{name}"),
                    why,
                }
            }
            other => other,
        }
    }
}

impl From<Error> for Fail {
    fn from(error: Error) -> Self {
        Self::Library(error)
    }
}

impl From<io::Error> for Fail {
    fn from(error: io::Error) -> Self {
        Self::System(error)
    }
}

thread_local! {
    static LAST: RefCell<Option<Owned<rlibzfs_error>>> = const { RefCell::new(None) };
}

/// What went wrong in the calling thread's last call that failed, which its next one that fails replaces. It is never
/// NULL. Before any call has failed, its code is `RLIBZFS_E_NONE`.
#[unsafe(no_mangle)]
pub extern "C" fn rlibzfs_last_error() -> *const rlibzfs_error {
    let last = LAST.try_with(|last| last.borrow().as_ref().map(Owned::as_ptr));
    last.ok().flatten().unwrap_or(&raw const NO_ERROR)
}

unsafe extern "C" {
    /// The address of the calling thread's `errno`.
    ///
    /// cbindgen:no-export
    #[link_name = "__errno_location"]
    pub(crate) fn errno_place() -> *mut c_int;
}

fn set_errno(errno: c_int) {
    // SAFETY: the C library returns the address of the calling thread's `errno`.
    unsafe { *errno_place() = errno };
}

fn keep(fail: &Fail) -> c_int {
    let error = Owned::new(|arena| describe(fail, arena));
    // SAFETY: `error` is alive.
    let errno = unsafe { (*error.as_ptr()).errnum };
    // A thread that is ending may have dropped its last error already.
    let _ = LAST.try_with(|last| last.replace(Some(error)));
    errno
}

fn run<T>(call: impl FnOnce() -> Result<T, Fail>) -> Result<T, c_int> {
    let fail = match catch_unwind(AssertUnwindSafe(call)) {
        Ok(Ok(value)) => return Ok(value),
        Ok(Err(fail)) => fail,
        Err(panic) => {
            let text = panic.downcast_ref::<String>().map(String::as_str);
            let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
            Fail::Bug(text.unwrap_or("no message").to_owned())
        }
    };
    Err(keep(&fail))
}

/// A call that returns 0, or -1 when it fails.
pub(crate) fn status(call: impl FnOnce() -> Result<(), Fail>) -> c_int {
    match run(call) {
        Ok(()) => 0,
        Err(errno) => {
            set_errno(errno);
            -1
        }
    }
}

/// A call that returns a pointer, or NULL when it fails. `None` is no failure, and clears `errno`.
pub(crate) fn pointer<T>(call: impl FnOnce() -> Result<Option<*mut T>, Fail>) -> *mut T {
    match run(call) {
        Ok(Some(pointer)) => pointer,
        Ok(None) => {
            set_errno(0);
            ptr::null_mut()
        }
        Err(errno) => {
            set_errno(errno);
            ptr::null_mut()
        }
    }
}

/// A call that returns 0 and writes its answer where the last argument points, or returns -1 when it fails.
///
/// # Safety
///
/// `place` is NULL or points to a `T` that can be written.
pub(crate) unsafe fn answer<T>(place: *mut T, call: impl FnOnce() -> Result<T, Fail>) -> c_int {
    status(|| {
        let value = call()?;
        if !place.is_null() {
            // SAFETY: as the caller says.
            unsafe { place.write(value) };
        }
        Ok(())
    })
}

/// A call that returns 0 and reports what it did where the last argument points, in a struct for C to free, or returns
/// -1 when it fails. The place is NULL until then, so that C can free it whatever the call returned.
///
/// # Safety
///
/// `place` is NULL or points to a pointer that can be written.
pub(crate) unsafe fn report<T: crate::give::Give>(
    place: *mut *mut T::C,
    call: impl FnOnce() -> Result<T, Fail>,
) -> c_int {
    // SAFETY: as the caller says.
    let place = unsafe { place.as_mut() };
    status(|| {
        let Some(place) = place else {
            return call().map(drop);
        };
        *place = ptr::null_mut();
        let value = call()?;
        *place = Owned::new(|arena| value.give(arena)).into_raw();
        Ok(())
    })
}

/// A call that returns an object with a `_close()` of its own, or NULL when it fails.
pub(crate) fn opened<T>(call: impl FnOnce() -> Result<T, Fail>) -> *mut T {
    pointer(|| Ok(Some(Box::into_raw(Box::new(call()?)))))
}

/// Closes what [`opened`] returned.
///
/// # Safety
///
/// `object` is NULL, or came from [`opened`] and is not used again.
pub(crate) unsafe fn close<T>(object: *mut T) {
    if !object.is_null() {
        // SAFETY: as the caller says.
        drop(unsafe { Box::from_raw(object) });
    }
}

/// A call that returns a struct for C to free, made of what the library returned.
pub(crate) fn result<T: crate::give::Give>(call: impl FnOnce() -> Result<T, Fail>) -> *mut T::C {
    pointer(|| {
        let value = call()?;
        Ok(Some(Owned::new(|arena| value.give(arena)).into_raw()))
    })
}

/// A call that returns a string for C to free.
pub(crate) fn text<T: AsRef<OsStr>>(call: impl FnOnce() -> Result<T, Fail>) -> *mut c_char {
    pointer(|| Ok(Some(block::text(call()?.as_ref().as_bytes()))))
}

#[cfg(test)]
mod tests;
