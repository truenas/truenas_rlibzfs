// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Turns what C passes into what the library takes.

use std::ffi::{CStr, OsStr, c_char, c_int};
use std::mem::MaybeUninit;
use std::os::fd::BorrowedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use crate::call::Fail;
use crate::give::rlibzfs_tristate;

/// An argument that C passes, or a field of one.
pub(crate) trait Take<T> {
    /// What the library takes, or [`Fail::Argument`] when C passed something else.
    ///
    /// # Safety
    ///
    /// C has written all of `self`. Each pointer in it is NULL or points to what the header says, which stays as it
    /// is for as long as the `T` is used.
    unsafe fn take(self) -> Result<T, Fail>;
}

impl Take<bool> for MaybeUninit<bool> {
    unsafe fn take(self) -> Result<bool, Fail> {
        // SAFETY: a `bool` is one byte, which the caller says that C has written.
        match unsafe { self.as_ptr().cast::<u8>().read() } {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(Fail::argument(format!("is {other}, which is neither true nor false"))),
        }
    }
}

impl Take<Option<bool>> for MaybeUninit<rlibzfs_tristate> {
    unsafe fn take(self) -> Result<Option<bool>, Fail> {
        use rlibzfs_tristate::*;
        // SAFETY: as the caller says.
        unsafe {
            listed(
                self,
                &[
                    (RLIBZFS_UNSET, None),
                    (RLIBZFS_NO, Some(false)),
                    (RLIBZFS_YES, Some(true)),
                ],
            )
        }
    }
}

impl<'a> Take<Option<&'a OsStr>> for *const c_char {
    unsafe fn take(self) -> Result<Option<&'a OsStr>, Fail> {
        if self.is_null() {
            return Ok(None);
        }
        // SAFETY: the caller says that a pointer that is not NULL is to a string.
        let text = unsafe { CStr::from_ptr(self) };
        Ok(Some(OsStr::from_bytes(text.to_bytes())))
    }
}

impl<'a> Take<Option<&'a str>> for *const c_char {
    unsafe fn take(self) -> Result<Option<&'a str>, Fail> {
        // SAFETY: as the caller says.
        let text: Option<&OsStr> = unsafe { self.take() }?;
        text.map(|text| text.to_str().ok_or_else(|| Fail::argument("is not UTF-8")))
            .transpose()
    }
}

impl<'a> Take<&'a str> for *const c_char {
    unsafe fn take(self) -> Result<&'a str, Fail> {
        // SAFETY: as the caller says.
        required(unsafe { self.take() }?)
    }
}

impl<'a> Take<Option<&'a Path>> for *const c_char {
    unsafe fn take(self) -> Result<Option<&'a Path>, Fail> {
        // SAFETY: as the caller says.
        let path: Option<&OsStr> = unsafe { self.take() }?;
        Ok(path.map(Path::new))
    }
}

impl<'a> Take<&'a Path> for *const c_char {
    unsafe fn take(self) -> Result<&'a Path, Fail> {
        // SAFETY: as the caller says.
        required(unsafe { self.take() }?)
    }
}

impl Take<u32> for u32 {
    unsafe fn take(self) -> Result<u32, Fail> {
        Ok(self)
    }
}

impl Take<u64> for u64 {
    unsafe fn take(self) -> Result<u64, Fail> {
        Ok(self)
    }
}

impl<'a> Take<BorrowedFd<'a>> for c_int {
    unsafe fn take(self) -> Result<BorrowedFd<'a>, Fail> {
        match self {
            ..0 => Err(Fail::argument(format!("is {self}, which is no descriptor"))),
            // SAFETY: the number is not -1, and a descriptor that is not open fails the calls that use it.
            _ => Ok(unsafe { BorrowedFd::borrow_raw(self) }),
        }
    }
}

impl Take<Option<u64>> for u64 {
    unsafe fn take(self) -> Result<Option<u64>, Fail> {
        Ok((self != 0).then_some(self))
    }
}

/// The items that C passes as a pointer and a count.
///
/// # Safety
///
/// `items` points to `count` items, or can be NULL when there is none.
pub(crate) unsafe fn items<'a, T>(items: *const T, count: usize) -> Result<&'a [T], Fail> {
    match (items.is_null(), count) {
        (_, 0) => Ok(&[]),
        (true, _) => Err(Fail::argument("is not given")),
        // SAFETY: as the caller says.
        (false, _) => Ok(unsafe { std::slice::from_raw_parts(items, count) }),
    }
}

/// What `take` makes of each item that C passes as a pointer and a count.
///
/// # Safety
///
/// As for [`items`].
pub(crate) unsafe fn each<'a, C: 'a, T>(
    array: *const C,
    count: usize,
    take: impl Fn(&'a C) -> Result<T, Fail>,
) -> Result<Vec<T>, Fail> {
    // SAFETY: as the caller says.
    let items = unsafe { items(array, count) }?.iter().enumerate();
    let taken = items.map(|(i, item)| take(item).map_err(|fail| fail.at(&format!("[{i}]"))));
    taken.collect()
}

/// What the library takes for each item that C passes as a pointer and a count.
///
/// # Safety
///
/// As for [`items`], and each item is as [`Take::take`] says.
pub(crate) unsafe fn all<C: Take<T> + Copy, T>(array: *const C, count: usize) -> Result<Vec<T>, Fail> {
    // SAFETY: as the caller says.
    unsafe { each(array, count, |item| item.take()) }
}

/// The value of an argument that a call cannot do without.
pub(crate) fn required<T>(value: Option<T>) -> Result<T, Fail> {
    value.ok_or_else(|| Fail::argument("is not given"))
}

/// The struct of arguments that C points to, or one of zeros for NULL.
///
/// # Safety
///
/// `args` is NULL or points to a struct that C has written all of. A `C` can be all zeros.
pub(crate) unsafe fn args<C: Copy>(args: *const C) -> C {
    match args.is_null() {
        // SAFETY: as the caller says.
        true => unsafe { MaybeUninit::zeroed().assume_init() },
        // SAFETY: as the caller says.
        false => unsafe { *args },
    }
}

/// Writes out how the struct of arguments that C passes becomes the library's, whose fields have the same names. The
/// fields after a semicolon are made of others by the functions they name. A field that either struct has and the list
/// lacks fails the build.
macro_rules! take {
    ($args:expr, $c:ident => $rust:ident {
        $($field:ident),* $(,)?
        $(; $($made:ident: $make:ident($($part:ident),*)),* $(,)?)?
    }) => {{
        let $c { $($field,)* $($($($part,)*)*)? } = $crate::take::args($args);
        $rust {
            $($field: $crate::take::Take::take($field).map_err(|fail| fail.at(stringify!($field)))?,)*
            $($($made: $make($($part),*)?,)*)?
        }
    }};
}

pub(crate) use take;

/// Reads an argument that a call takes by itself, or an array with its count.
macro_rules! arg {
    ($arg:ident) => {
        $crate::take::Take::take($arg).map_err(|fail| fail.at(stringify!($arg)))?
    };
    ($array:ident, $count:ident) => {
        $crate::take::all($array, $count).map_err(|fail| fail.at(stringify!($array)))?
    };
}

pub(crate) use arg;

/// The flags of an argument that has one the library does not know.
pub(crate) fn unknown_flag(flags: u32) -> Fail {
    Fail::argument(format!("has a flag that is not known: {flags:#x}"))
}

/// The number in an enum that C passes, which can be one that its type does not list.
///
/// # Safety
///
/// C has written all of `given`, and a `C` is an enum of C.
pub(crate) unsafe fn number<C: Copy>(given: MaybeUninit<C>) -> u32 {
    const { assert!(size_of::<C>() == size_of::<u32>() && align_of::<C>() == align_of::<u32>()) };
    // SAFETY: an enum of C is as large as the number and aligned like it, and the caller says that C has written it.
    unsafe { given.as_ptr().cast::<u32>().read() }
}

/// The value for an enum that C passes.
///
/// # Safety
///
/// As for [`number`].
pub(crate) unsafe fn listed<C: Copy, T: Copy>(given: MaybeUninit<C>, values: &[(C, T)]) -> Result<T, Fail> {
    // SAFETY: as the caller says, and a value of the enum is written too.
    let number = |value: MaybeUninit<C>| unsafe { number(value) };
    let given = number(given);
    match values
        .iter()
        .find(|(listed, _)| number(MaybeUninit::new(*listed)) == given)
    {
        Some((_, value)) => Ok(*value),
        None => Err(Fail::argument(format!("is {given}, which it cannot be"))),
    }
}

/// Ties each value of an enum of the library to the one that C has for it.
macro_rules! choice {
    ($rust:ident => $c:ident { $($variant:ident: $value:ident),* $(,)? }) => {
        impl $crate::give::Give for $rust {
            type C = $c;

            fn give(&self, _: &mut $crate::block::Arena) -> $c {
                match self {
                    $(Self::$variant => $c::$value,)*
                }
            }
        }

        impl $crate::give::Numbered for $rust {
            const VALUES: &'static [(Self, u32)] = &[$((Self::$variant, $c::$value as u32)),*];
        }

        impl $crate::take::Take<$rust> for ::std::mem::MaybeUninit<$c> {
            unsafe fn take(self) -> Result<$rust, $crate::call::Fail> {
                // SAFETY: as the caller says, and `$c` is an enum of C.
                unsafe { $crate::take::listed(self, &[$(($c::$value, $rust::$variant)),*]) }
            }
        }
    };
}

pub(crate) use choice;

#[cfg(test)]
mod tests;
