// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::{CStr, CString};

use crate::error::{AddError, LookupError, LookupErrorKind};
use crate::{CStrings, DataType, NvValue};

/// The longest name, in bytes without the terminator, that the 16-bit `nvp_name_sz` field can describe.
pub const MAX_NAME_LEN: usize = i16::MAX as usize - 1;

/// The persistent flags of a list, `nvl_nvflag`.
///
/// They decide what adding a pair replaces. A packed list carries them, so a decoded list keeps the rule it was
/// built under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct NvFlags(u32);

impl NvFlags {
    /// No flag: adding a pair never replaces one.
    pub const NONE: Self = Self(0);
    /// `NV_UNIQUE_NAME`: adding a pair replaces every pair with its name.
    pub const UNIQUE_NAME: Self = Self(0x1);
    /// `NV_UNIQUE_NAME_TYPE`: adding a pair replaces every pair with its name and type.
    pub const UNIQUE_NAME_TYPE: Self = Self(0x2);

    /// The flags with the given bits, kept as they are, including bits that mean nothing.
    pub const fn from_bits_retain(bits: u32) -> Self {
        Self(bits)
    }

    /// The raw bits.
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Whether `NV_UNIQUE_NAME` is set.
    pub const fn unique_name(self) -> bool {
        self.0 & Self::UNIQUE_NAME.0 != 0
    }

    /// Whether `NV_UNIQUE_NAME_TYPE` is set.
    pub const fn unique_name_type(self) -> bool {
        self.0 & Self::UNIQUE_NAME_TYPE.0 != 0
    }

    pub(crate) const fn embedded(self) -> Self {
        Self(self.0 & (Self::UNIQUE_NAME.0 | Self::UNIQUE_NAME_TYPE.0))
    }
}

/// A name and its value.
#[derive(Clone, Debug, PartialEq)]
pub struct NvPair {
    name: CString,
    value: NvValue,
}

impl NvPair {
    /// The name.
    pub fn name(&self) -> &CStr {
        &self.name
    }

    /// The name, if it is UTF-8.
    #[inline]
    pub fn name_str(&self) -> Option<&str> {
        self.name.to_str().ok()
    }

    /// The value.
    pub fn value(&self) -> &NvValue {
        &self.value
    }

    /// The name and value.
    pub fn into_parts(self) -> (CString, NvValue) {
        (self.name, self.value)
    }

    pub(crate) fn new_unchecked(name: CString, value: NvValue) -> Self {
        Self { name, value }
    }

    fn checked(name: &[u8], value: NvValue) -> Result<Self, AddError> {
        if name.len() > MAX_NAME_LEN {
            return Err(AddError::NameTooLong);
        }
        let name = CString::new(name).map_err(|_| AddError::NulInName)?;
        Ok(Self { name, value })
    }
}

fn string(value: &str) -> Result<NvValue, AddError> {
    CString::new(value)
        .map(NvValue::String)
        .map_err(|_| AddError::NulInString)
}

fn string_array<S: AsRef<str>>(values: &[S]) -> Result<NvValue, AddError> {
    let mut array = CStrings::new();
    for s in values {
        array.push(&CString::new(s.as_ref()).map_err(|_| AddError::NulInString)?);
    }
    Ok(NvValue::StringArray(array))
}

/// An ordered list of name-value pairs, an `nvlist_t`.
///
/// Pairs keep the order they were added in, which is the order they are packed in. A lookup returns the newest
/// pair that matches, as libnvpair does, and scans the list to find it. Code that reads many names from a long list
/// should walk it once with [`NvList::iter`]. [`NvList::add`] scans as well, so code that builds a long list from
/// distinct names should append with [`NvList::push`].
#[derive(Clone, Debug, PartialEq)]
pub struct NvList {
    flags: NvFlags,
    pairs: Vec<NvPair>,
}

impl Default for NvList {
    fn default() -> Self {
        Self::new()
    }
}

impl NvList {
    /// An empty list with [`NvFlags::UNIQUE_NAME`], the flags `fnvlist_alloc` uses and the kernel expects of
    /// ioctl input.
    pub fn new() -> Self {
        Self::with_flags(NvFlags::UNIQUE_NAME)
    }

    /// An empty list with the given flags.
    pub fn with_flags(flags: NvFlags) -> Self {
        Self::from_pairs(flags, Vec::new())
    }

    pub(crate) fn from_pairs(flags: NvFlags, pairs: Vec<NvPair>) -> Self {
        Self { flags, pairs }
    }

    pub(crate) fn from_stack(flags: NvFlags, stack: &mut Vec<NvPair>, start: usize, depth: usize) -> Self {
        let pairs = if depth == 0 {
            let mut pairs = std::mem::take(stack);
            pairs.shrink_to_fit();
            pairs
        } else {
            stack.split_off(start)
        };
        Self::from_pairs(flags, pairs)
    }

    /// The list's flags.
    pub fn flags(&self) -> NvFlags {
        self.flags
    }

    /// The number of pairs.
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    /// Whether the list has no pairs.
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// The pairs, in order.
    pub fn iter(&self) -> std::slice::Iter<'_, NvPair> {
        self.pairs.iter()
    }

    /// Adds a pair under the list's flags.
    ///
    /// With [`NvFlags::UNIQUE_NAME`] every pair with the name is removed first, and with
    /// [`NvFlags::UNIQUE_NAME_TYPE`] every pair with the name and the value's type. The new pair goes last either way
    /// (`nvlist_add_common` in `module/nvpair/nvpair.c`). Finding those pairs scans the list, so code that builds a
    /// list from names that are distinct already uses [`NvList::push`].
    pub fn add(&mut self, name: &str, value: impl Into<NvValue>) -> Result<(), AddError> {
        self.add_bytes(name.as_bytes(), value.into())
    }

    /// Adds a pair whose name may not be UTF-8. See [`NvList::add`].
    pub fn add_bytes(&mut self, name: &[u8], value: NvValue) -> Result<(), AddError> {
        let pair = NvPair::checked(name, value)?;
        if self.flags.unique_name() {
            self.remove_where(name, |_| true);
        } else if self.flags.unique_name_type() {
            let ty = pair.value.data_type();
            self.remove_where(name, |p| p.value.data_type() == ty);
        }
        self.pairs.push(pair);
        Ok(())
    }

    /// Adds a string.
    pub fn add_string(&mut self, name: &str, value: &str) -> Result<(), AddError> {
        self.add_bytes(name.as_bytes(), string(value)?)
    }

    /// Appends a pair without looking for pairs with the same name, so building a list takes linear time. It is for
    /// names that are distinct already, such as the fields of a struct or the keys of a map.
    ///
    /// The name and value are checked as in [`NvList::add`]. A repeated name stays in the list and is packed twice,
    /// whatever the list's flags.
    pub fn push(&mut self, name: &str, value: impl Into<NvValue>) -> Result<(), AddError> {
        self.pairs.push(NvPair::checked(name.as_bytes(), value.into())?);
        Ok(())
    }

    /// Appends a string. See [`NvList::push`].
    pub fn push_string(&mut self, name: &str, value: &str) -> Result<(), AddError> {
        self.push(name, string(value)?)
    }

    /// Appends an array of strings. See [`NvList::push`].
    pub fn push_string_array<S: AsRef<str>>(&mut self, name: &str, values: &[S]) -> Result<(), AddError> {
        self.push(name, string_array(values)?)
    }

    /// Removes every pair with the name and returns how many there were.
    pub fn remove(&mut self, name: &str) -> usize {
        self.remove_where(name.as_bytes(), |_| true)
    }

    fn get_pair(&self, name: &str) -> Option<&NvPair> {
        self.named(name.as_bytes()).next()
    }

    /// The value of the newest pair with the name, of any type.
    pub fn get(&self, name: &str) -> Option<&NvValue> {
        self.get_pair(name).map(|p| &p.value)
    }

    /// The value that [`NvList::get`] returns, to change where it is.
    pub fn get_mut(&mut self, name: &str) -> Option<&mut NvValue> {
        let name = name.as_bytes();
        let pair = self.pairs.iter_mut().rev().find(|pair| pair.name.as_bytes() == name)?;
        Some(&mut pair.value)
    }

    /// Whether any pair has the name.
    pub fn contains(&self, name: &str) -> bool {
        self.get_pair(name).is_some()
    }

    /// Whether a [`NvValue::Boolean`] with the name is present, the way such flags are read. Pairs count as in
    /// [`NvList::lookup`].
    pub fn has_boolean(&self, name: &str) -> bool {
        matches!(self.typed(name.as_bytes(), DataType::Boolean), Ok(Some(_)))
    }

    /// The value of the newest pair with the name and the type `T` reads.
    ///
    /// A name whose pairs all have another type is [`LookupErrorKind::WrongType`] rather than missing. Under
    /// [`NvFlags::UNIQUE_NAME`] without [`NvFlags::UNIQUE_NAME_TYPE`] only the newest pair with the name counts, as in
    /// libnvpair (`nvt_nvpair_match`), which matters only for a decoded stream that repeats a name.
    pub fn lookup<'a, T: FromNvValue<'a>>(&'a self, name: &str) -> Result<T, LookupError> {
        match self.lookup_opt(name)? {
            Some(v) => Ok(v),
            None => Err(LookupError::new(name.as_bytes(), LookupErrorKind::Missing)),
        }
    }

    /// As [`NvList::lookup`], with a missing name as `None`. A pair of the wrong type is still an error.
    pub fn lookup_opt<'a, T: FromNvValue<'a>>(&'a self, name: &str) -> Result<Option<T>, LookupError> {
        let error = |kind| LookupError::new(name.as_bytes(), kind);
        match self.typed(name.as_bytes(), T::TYPE) {
            Ok(Some(value)) => T::from_value(value).map(Some).map_err(error),
            Ok(None) => Ok(None),
            Err(found) => Err(error(LookupErrorKind::WrongType {
                expected: T::TYPE,
                found,
            })),
        }
    }

    fn typed(&self, name: &[u8], ty: DataType) -> Result<Option<&NvValue>, DataType> {
        let newest_only = self.flags.unique_name() && !self.flags.unique_name_type();
        let mut found = None;
        for pair in self.named(name) {
            if pair.value.data_type() == ty {
                return Ok(Some(&pair.value));
            }
            found.get_or_insert(pair.value.data_type());
            if newest_only {
                break;
            }
        }
        found.map_or(Ok(None), Err)
    }

    fn named(&self, name: &[u8]) -> impl Iterator<Item = &NvPair> {
        self.pairs.iter().rev().filter(move |p| p.name.as_bytes() == name)
    }

    fn remove_where(&mut self, name: &[u8], mut doomed: impl FnMut(&NvPair) -> bool) -> usize {
        let before = self.pairs.len();
        self.pairs.retain(|p| p.name.as_bytes() != name || !doomed(p));
        before - self.pairs.len()
    }
}

impl<'a> IntoIterator for &'a NvList {
    type Item = &'a NvPair;
    type IntoIter = std::slice::Iter<'a, NvPair>;

    fn into_iter(self) -> Self::IntoIter {
        self.pairs.iter()
    }
}

impl IntoIterator for NvList {
    type Item = NvPair;
    type IntoIter = std::vec::IntoIter<NvPair>;

    fn into_iter(self) -> Self::IntoIter {
        self.pairs.into_iter()
    }
}

/// Appends the pairs as [`NvList::push`] does, keeping a repeated name.
impl Extend<NvPair> for NvList {
    fn extend<I: IntoIterator<Item = NvPair>>(&mut self, pairs: I) {
        self.pairs.extend(pairs);
    }
}

mod sealed {
    pub trait Sealed {}
}

/// A Rust type that a pair of one [`DataType`] reads as, for [`NvList::lookup`].
pub trait FromNvValue<'a>: Sized + sealed::Sealed {
    /// The type a pair must have.
    const TYPE: DataType;

    /// Reads `value`, whose type is [`Self::TYPE`].
    #[doc(hidden)]
    fn from_value(value: &'a NvValue) -> Result<Self, LookupErrorKind>;
}

macro_rules! from_copy {
    ($($t:ty => $variant:ident),* $(,)?) => {
        $(
            impl sealed::Sealed for $t {}
            impl<'a> FromNvValue<'a> for $t {
                const TYPE: DataType = DataType::$variant;
                fn from_value(value: &'a NvValue) -> Result<Self, LookupErrorKind> {
                    match value {
                        NvValue::$variant(v) => Ok(*v),
                        _ => unreachable!("lookup_opt checks the type"),
                    }
                }
            }
        )*
    };
}

from_copy! {
    bool => BooleanValue,
    i8 => Int8,
    u8 => Uint8,
    i16 => Int16,
    u16 => Uint16,
    i32 => Int32,
    u32 => Uint32,
    i64 => Int64,
    u64 => Uint64,
    f64 => Double,
}

macro_rules! from_ref {
    ($($t:ty => $variant:ident),* $(,)?) => {
        $(
            impl sealed::Sealed for &$t {}
            impl<'a> FromNvValue<'a> for &'a $t {
                const TYPE: DataType = DataType::$variant;
                fn from_value(value: &'a NvValue) -> Result<Self, LookupErrorKind> {
                    match value {
                        NvValue::$variant(v) => Ok(v),
                        _ => unreachable!("lookup_opt checks the type"),
                    }
                }
            }
        )*
    };
}

from_ref! {
    CStr => String,
    NvList => Nvlist,
    [NvList] => NvlistArray,
    [bool] => BooleanArray,
    [i8] => Int8Array,
    [u8] => Uint8Array,
    [i16] => Int16Array,
    [u16] => Uint16Array,
    [i32] => Int32Array,
    [u32] => Uint32Array,
    [i64] => Int64Array,
    [u64] => Uint64Array,
    CStrings => StringArray,
}

impl sealed::Sealed for &str {}

impl<'a> FromNvValue<'a> for &'a str {
    const TYPE: DataType = DataType::String;

    fn from_value(value: &'a NvValue) -> Result<Self, LookupErrorKind> {
        match value {
            NvValue::String(s) => s.to_str().map_err(|_| LookupErrorKind::NotUtf8),
            _ => unreachable!("lookup_opt checks the type"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_too_long_for_nvp_name_sz_is_an_error_to_pack_rather_than_a_panic_or_a_wrong_size() {
        let pair = NvPair::new_unchecked(CString::new("n".repeat(MAX_NAME_LEN + 1)).unwrap(), NvValue::Uint64(1));
        let l = NvList::from_pairs(NvFlags::UNIQUE_NAME, vec![pair]);
        assert_eq!(l.pack_native(), Err(crate::EncodeError::TooLarge));
    }

    fn names(l: &NvList) -> Vec<(&str, DataType)> {
        l.iter()
            .map(|p| (p.name_str().unwrap(), p.value().data_type()))
            .collect()
    }

    #[test]
    fn unique_name_replaces_every_pair_with_the_name_and_appends() {
        let mut l = NvList::new();
        l.add("a", 1u64).unwrap();
        l.add("b", 2u64).unwrap();
        l.add_string("a", "x").unwrap();
        assert_eq!(names(&l), [("b", DataType::Uint64), ("a", DataType::String)]);
    }

    #[test]
    fn get_mut_changes_the_newest_pair_of_a_name_where_it_is() {
        let mut l = NvList::with_flags(NvFlags::UNIQUE_NAME_TYPE);
        l.add("k", 1u64).unwrap();
        l.add_string("k", "s").unwrap();
        l.add("last", 2u64).unwrap();
        *l.get_mut("k").unwrap() = NvValue::Boolean;
        assert_eq!(l.get_mut("other"), None);
        assert_eq!(
            names(&l),
            [
                ("k", DataType::Uint64),
                ("k", DataType::Boolean),
                ("last", DataType::Uint64)
            ]
        );
    }

    #[test]
    fn unique_name_type_replaces_only_the_same_type() {
        let mut l = NvList::with_flags(NvFlags::UNIQUE_NAME_TYPE);
        l.add("k", 1u64).unwrap();
        l.add_string("k", "s").unwrap();
        l.add("k", 3u64).unwrap();
        assert_eq!(names(&l), [("k", DataType::String), ("k", DataType::Uint64)]);
        assert_eq!(l.lookup::<u64>("k").unwrap(), 3);
        assert_eq!(l.lookup::<&str>("k").unwrap(), "s");
    }

    #[test]
    fn no_flags_keeps_duplicates_and_lookup_takes_the_newest() {
        let mut l = NvList::with_flags(NvFlags::NONE);
        l.add("k", 1u64).unwrap();
        l.add("k", 2u64).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l.lookup::<u64>("k").unwrap(), 2);
    }

    #[test]
    fn decoded_duplicates_are_shadowed_as_in_libnvpair() {
        let decoded = |flags| {
            NvList::from_pairs(
                flags,
                vec![
                    NvPair::new_unchecked(c"k".into(), NvValue::Uint64(1)),
                    NvPair::new_unchecked(c"k".into(), NvValue::String(c"s".into())),
                ],
            )
        };
        let l = decoded(NvFlags::UNIQUE_NAME);
        assert_eq!(l.len(), 2);
        assert!(matches!(
            l.lookup::<u64>("k").unwrap_err().kind(),
            LookupErrorKind::WrongType {
                expected: DataType::Uint64,
                found: DataType::String
            }
        ));
        assert_eq!(l.lookup::<&str>("k").unwrap(), "s");
        let both = NvFlags::from_bits_retain(NvFlags::UNIQUE_NAME.bits() | NvFlags::UNIQUE_NAME_TYPE.bits());
        for flags in [NvFlags::UNIQUE_NAME_TYPE, both, NvFlags::NONE] {
            assert_eq!(decoded(flags).lookup::<u64>("k").unwrap(), 1, "{flags:?}");
        }
        let flag = |flags| {
            NvList::from_pairs(
                flags,
                vec![
                    NvPair::new_unchecked(c"f".into(), NvValue::Boolean),
                    NvPair::new_unchecked(c"f".into(), NvValue::Uint64(1)),
                ],
            )
        };
        assert!(!flag(NvFlags::UNIQUE_NAME).has_boolean("f"));
        assert!(flag(NvFlags::UNIQUE_NAME_TYPE).has_boolean("f"));
    }

    #[test]
    fn adding_a_repeated_decoded_name_removes_every_copy() {
        let mut l = NvList::from_pairs(
            NvFlags::UNIQUE_NAME,
            vec![
                NvPair::new_unchecked(c"k".into(), NvValue::Uint64(1)),
                NvPair::new_unchecked(c"k".into(), NvValue::Uint64(2)),
            ],
        );
        l.add("k", 3u64).unwrap();
        assert_eq!(names(&l), [("k", DataType::Uint64)]);
        assert_eq!(l.lookup::<u64>("k").unwrap(), 3);
    }

    #[test]
    fn push_appends_without_replacing_a_repeated_name() {
        let mut l = NvList::new();
        l.push("k", 1u64).unwrap();
        l.push_string("k", "s").unwrap();
        l.push("f", NvValue::Boolean).unwrap();
        l.push_string_array("k", &["a"]).unwrap();
        assert_eq!(
            names(&l),
            [
                ("k", DataType::Uint64),
                ("k", DataType::String),
                ("f", DataType::Boolean),
                ("k", DataType::StringArray)
            ]
        );
    }

    #[test]
    fn lookup_tells_missing_from_wrong_type() {
        let mut l = NvList::new();
        l.add_string("s", "v").unwrap();
        let err = l.lookup::<u64>("s").unwrap_err();
        assert_eq!(
            err.kind(),
            &LookupErrorKind::WrongType {
                expected: DataType::Uint64,
                found: DataType::String
            }
        );
        assert!(l.lookup::<u64>("nope").unwrap_err().is_missing());
        assert_eq!(l.lookup_opt::<u64>("nope").unwrap(), None);
        assert!(l.lookup_opt::<u64>("s").is_err());
    }

    #[test]
    fn lookup_str_rejects_invalid_utf8() {
        let mut l = NvList::new();
        l.add_bytes(b"p", NvValue::String(CString::new(vec![0xff, 0xfe]).unwrap()))
            .unwrap();
        assert_eq!(l.lookup::<&str>("p").unwrap_err().kind(), &LookupErrorKind::NotUtf8);
        assert_eq!(l.lookup::<&CStr>("p").unwrap().to_bytes(), [0xff, 0xfe]);
    }

    #[test]
    fn add_and_push_reject_what_the_wire_cannot_carry() {
        let mut l = NvList::new();
        assert_eq!(l.add("a\0b", 1u64), Err(AddError::NulInName));
        assert_eq!(l.add_string("a", "x\0y"), Err(AddError::NulInString));
        assert_eq!(l.add(&"n".repeat(MAX_NAME_LEN + 1), 1u64), Err(AddError::NameTooLong));
        assert_eq!(l.push("a\0b", 1u64), Err(AddError::NulInName));
        assert_eq!(l.push_string("a", "x\0y"), Err(AddError::NulInString));
        assert_eq!(l.push_string_array("a", &["ok", "x\0"]), Err(AddError::NulInString));
        assert_eq!(l.push(&"n".repeat(MAX_NAME_LEN + 1), 1u64), Err(AddError::NameTooLong));
        l.add(&"n".repeat(MAX_NAME_LEN), 1u64).unwrap();
        l.push(&"m".repeat(MAX_NAME_LEN), 1u64).unwrap();
        assert_eq!(l.len(), 2);
    }

    #[test]
    fn has_boolean_requires_the_presence_type() {
        let mut l = NvList::with_flags(NvFlags::NONE);
        l.add("f", true).unwrap();
        assert!(!l.has_boolean("f"));
        l.add("f", NvValue::Boolean).unwrap();
        assert!(l.has_boolean("f"));
    }
}
