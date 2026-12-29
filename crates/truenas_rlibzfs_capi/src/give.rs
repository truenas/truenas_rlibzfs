// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Turns what the library returns into what C reads.

use std::ffi::{CString, OsStr, OsString, c_char, c_void};
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::LazyLock;

use truenas_rlibzfs::truenas_nvpair::NvList;

use crate::RLIBZFS_NONE;
use crate::block::Arena;
use crate::call::pointer;
use crate::take::number;

/// A value with a form in C.
pub(crate) trait Give {
    type C;

    /// The form in C, whose strings and arrays go to `arena`.
    fn give(&self, arena: &mut Arena) -> Self::C;
}

/// A value whose form in C is a struct, so that an optional one is a pointer.
pub(crate) trait GiveStruct: Give {}

macro_rules! same {
    ($($type:ty)*) => {
        $(impl Give for $type {
            type C = $type;

            fn give(&self, _: &mut Arena) -> $type {
                *self
            }
        })*
    };
}

same!(bool u32 u64 usize [u64; 6]);

macro_rules! text {
    ($($type:ty)*) => {
        $(
            impl Give for $type {
                type C = *const c_char;

                fn give(&self, arena: &mut Arena) -> *const c_char {
                    let text: &OsStr = self.as_ref();
                    arena.text(text.as_bytes())
                }
            }

            impl Give for Option<$type> {
                type C = *const c_char;

                fn give(&self, arena: &mut Arena) -> *const c_char {
                    self.as_ref().map_or(ptr::null(), |text| text.give(arena))
                }
            }
        )*
    };
}

text!(String &str OsString &OsStr PathBuf &Path);

impl Give for Option<u64> {
    type C = u64;

    fn give(&self, _: &mut Arena) -> u64 {
        self.unwrap_or(RLIBZFS_NONE)
    }
}

impl Give for Option<f64> {
    type C = f64;

    fn give(&self, _: &mut Arena) -> f64 {
        self.unwrap_or(-1.0)
    }
}

/// Yes or no, where there can be neither.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_tristate {
    /// Not known, or not given.
    RLIBZFS_UNSET = 0,
    /// No.
    RLIBZFS_NO = 1,
    /// Yes.
    RLIBZFS_YES = 2,
}

impl Give for Option<bool> {
    type C = rlibzfs_tristate;

    fn give(&self, _: &mut Arena) -> rlibzfs_tristate {
        match self {
            None => rlibzfs_tristate::RLIBZFS_UNSET,
            Some(false) => rlibzfs_tristate::RLIBZFS_NO,
            Some(true) => rlibzfs_tristate::RLIBZFS_YES,
        }
    }
}

impl<T: GiveStruct> Give for Option<T> {
    type C = *const T::C;

    fn give(&self, arena: &mut Arena) -> *const T::C {
        self.as_ref().map_or(ptr::null(), |value| {
            let value = value.give(arena);
            arena.one(value)
        })
    }
}

impl<T: Give> Give for &T {
    type C = T::C;

    fn give(&self, arena: &mut Arena) -> T::C {
        T::give(self, arena)
    }
}

impl<T: GiveStruct> GiveStruct for &T {}

impl<T: Give> Give for Box<T> {
    type C = T::C;

    fn give(&self, arena: &mut Arena) -> T::C {
        T::give(self, arena)
    }
}

impl<T: GiveStruct> GiveStruct for Box<T> {}

/// Names of pools, resources or properties.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_names {
    /// The names.
    pub items: *const *const c_char,
    /// How many there are.
    pub count: usize,
}

impl Give for Vec<String> {
    type C = rlibzfs_names;

    fn give(&self, arena: &mut Arena) -> rlibzfs_names {
        let (items, count) = array(self, arena);
        rlibzfs_names { items, count }
    }
}

/// An nvlist in its native encoding, which `nvlist_unpack()` of libnvpair reads.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_nvlist {
    /// The packed list, or NULL when there is none. One that nests more than 20 lists deep, which the kernel never
    /// writes, is left out as well.
    pub bytes: *const c_void,
    /// How many bytes it takes.
    pub size: usize,
}

impl Give for NvList {
    type C = rlibzfs_nvlist;

    fn give(&self, arena: &mut Arena) -> rlibzfs_nvlist {
        let bytes = self.pack_native().unwrap_or_default();
        rlibzfs_nvlist {
            size: bytes.len(),
            bytes: arena.array(bytes).cast(),
        }
    }
}

impl Give for Option<NvList> {
    type C = rlibzfs_nvlist;

    fn give(&self, arena: &mut Arena) -> rlibzfs_nvlist {
        match self {
            Some(list) => list.give(arena),
            None => rlibzfs_nvlist {
                bytes: ptr::null(),
                size: 0,
            },
        }
    }
}

/// An enum of the library's, with the number that C has for each value.
pub(crate) trait Numbered: Copy + 'static {
    const VALUES: &'static [(Self, u32)];
}

/// The names of an enum's values by their numbers, which stay for as long as the program runs.
pub(crate) type Names = LazyLock<Vec<(u32, CString)>>;

pub(crate) fn names_of<T: Numbered, N: Into<Vec<u8>>>(name: impl Fn(T) -> Option<N>) -> Vec<(u32, CString)> {
    let named = |&(value, number): &(T, u32)| Some((number, CString::new(name(value)?).ok()?));
    T::VALUES.iter().filter_map(named).collect()
}

/// A call that returns the name of an enum's value, or NULL when it has none.
///
/// # Safety
///
/// C has written all of `value`, and a `C` is an enum of C.
pub(crate) unsafe fn name<C: Copy>(names: &'static Names, value: MaybeUninit<C>) -> *const c_char {
    // SAFETY: as the caller says.
    let value = unsafe { number(value) };
    pointer(|| {
        let named = names.iter().find(|(number, _)| *number == value);
        Ok(named.map(|(_, name)| name.as_ptr().cast_mut()))
    })
}

/// A state of the kernel's, whose number can be one that the enum does not list.
pub(crate) fn state<C>(number: u32) -> MaybeUninit<C> {
    const { assert!(size_of::<C>() == size_of::<u32>() && align_of::<C>() == align_of::<u32>()) };
    let mut state = MaybeUninit::<C>::uninit();
    // SAFETY: an enum of C is as large as the number and aligned like it.
    unsafe { state.as_mut_ptr().cast::<u32>().write(number) };
    state
}

/// Ties each state of the library's to the one that C has for it. A number that the library does not know stays as it
/// is.
macro_rules! states {
    ($rust:ident => $c:ident { $($variant:ident: $value:ident),* $(,)? }) => {
        impl $crate::give::Give for $rust {
            type C = ::std::mem::MaybeUninit<$c>;

            fn give(&self, _: &mut $crate::block::Arena) -> ::std::mem::MaybeUninit<$c> {
                $crate::give::state(match self {
                    $(Self::$variant => $c::$value as u32,)*
                    Self::Other(number) => u32::try_from(*number).unwrap_or(u32::MAX),
                })
            }
        }

        impl $crate::give::Numbered for $rust {
            const VALUES: &'static [(Self, u32)] = &[$((Self::$variant, $c::$value as u32)),*];
        }
    };
}

pub(crate) use states;

/// The array of the items, NULL when there is none, and how many there are.
pub(crate) fn array<T: Give>(items: impl IntoIterator<Item = T>, arena: &mut Arena) -> (*const T::C, usize) {
    let items: Vec<T::C> = items.into_iter().map(|item| item.give(arena)).collect();
    let count = items.len();
    (arena.array(items), count)
}

/// The array of an optional list, which is NULL only when there is no list.
pub(crate) fn list<T: Give>(items: Option<&[T]>, arena: &mut Arena) -> (*const T::C, usize) {
    match items {
        None => (ptr::null(), 0),
        Some([]) => (ptr::NonNull::dangling().as_ptr(), 0),
        Some(items) => array(items, arena),
    }
}

/// Makes the struct that C reads of one of the library's, for a struct that [`give!`] cannot make. The fields that are
/// listed first become those with the same names. Those after the semicolon are left to the code around, which has a
/// variable for each field of C after the arrow. A field that either struct has and the lists lack fails the build.
macro_rules! convert {
    ($value:expr, $arena:expr, $rust:ident { $($field:ident),* $(,)?; $($left:ident),* $(,)? } =>
        $c:ident { $($made:ident),* $(,)? }) => {{
        let $rust { $($field,)* $($left: _,)* } = $value;
        $c {
            $($field: $crate::give::Give::give($field, $arena),)*
            $($made,)*
        }
    }};
}

pub(crate) use convert;

/// Writes out how a struct of the library becomes the one that C reads, whose fields have the same names. After a
/// semicolon come the arrays with the names of their counts, and after `with` what a method of the library's struct
/// returns. A field that either struct has and the list lacks fails the build.
macro_rules! give {
    ($rust:ty => $c:ident { $($field:ident),* $(,)? $(; $($list:ident: $count:ident),* $(,)?)? }
        $(with { $($made:ident: $make:expr),* $(,)? })?) => {
        impl $crate::give::Give for $rust {
            type C = $c;

            fn give(&self, arena: &mut $crate::block::Arena) -> $c {
                let Self { $($field,)* $($($list,)*)? } = self;
                $($(let ($list, $count) = $crate::give::array($list.iter(), arena);)*)?
                $c {
                    $($field: $crate::give::Give::give($field, arena),)*
                    $($($list, $count,)*)?
                    $($($made: $crate::give::Give::give(&$make(self), arena),)*)?
                }
            }
        }

        impl $crate::give::GiveStruct for $rust {}
    };
}

pub(crate) use give;

#[cfg(test)]
mod tests;
