// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::{CStr, CString};
use std::fmt;

use crate::NvList;

/// The type of a pair's value, `data_type_t` in `include/sys/nvpair.h`.
///
/// The discriminants are the wire codes, which are frozen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(i32)]
pub enum DataType {
    /// A name with no value, whose presence is the information.
    Boolean = 1,
    /// `uchar_t`.
    Byte = 2,
    /// `int16_t`.
    Int16 = 3,
    /// `uint16_t`.
    Uint16 = 4,
    /// `int32_t`.
    Int32 = 5,
    /// `uint32_t`.
    Uint32 = 6,
    /// `int64_t`.
    Int64 = 7,
    /// `uint64_t`.
    Uint64 = 8,
    /// A NUL-terminated string.
    String = 9,
    /// An array of `uchar_t`.
    ByteArray = 10,
    /// An array of `int16_t`.
    Int16Array = 11,
    /// An array of `uint16_t`.
    Uint16Array = 12,
    /// An array of `int32_t`.
    Int32Array = 13,
    /// An array of `uint32_t`.
    Uint32Array = 14,
    /// An array of `int64_t`.
    Int64Array = 15,
    /// An array of `uint64_t`.
    Uint64Array = 16,
    /// An array of NUL-terminated strings.
    StringArray = 17,
    /// `hrtime_t`, a signed count of nanoseconds.
    Hrtime = 18,
    /// An embedded name-value list.
    Nvlist = 19,
    /// An array of embedded name-value lists.
    NvlistArray = 20,
    /// `boolean_t`, which is 0 or 1.
    BooleanValue = 21,
    /// `int8_t`.
    Int8 = 22,
    /// `uint8_t`.
    Uint8 = 23,
    /// An array of `boolean_t`.
    BooleanArray = 24,
    /// An array of `int8_t`.
    Int8Array = 25,
    /// An array of `uint8_t`.
    Uint8Array = 26,
    /// `double`. The kernel rejects it, so it only travels between user programs.
    Double = 27,
}

impl DataType {
    /// The wire code of the type.
    pub const fn code(self) -> i32 {
        self as i32
    }

    /// The type with wire code `code`, if there is one.
    pub const fn from_code(code: i32) -> Option<Self> {
        Some(match code {
            1 => Self::Boolean,
            2 => Self::Byte,
            3 => Self::Int16,
            4 => Self::Uint16,
            5 => Self::Int32,
            6 => Self::Uint32,
            7 => Self::Int64,
            8 => Self::Uint64,
            9 => Self::String,
            10 => Self::ByteArray,
            11 => Self::Int16Array,
            12 => Self::Uint16Array,
            13 => Self::Int32Array,
            14 => Self::Uint32Array,
            15 => Self::Int64Array,
            16 => Self::Uint64Array,
            17 => Self::StringArray,
            18 => Self::Hrtime,
            19 => Self::Nvlist,
            20 => Self::NvlistArray,
            21 => Self::BooleanValue,
            22 => Self::Int8,
            23 => Self::Uint8,
            24 => Self::BooleanArray,
            25 => Self::Int8Array,
            26 => Self::Uint8Array,
            27 => Self::Double,
            _ => return None,
        })
    }

    /// The name libnvpair prints for the type.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Boolean => "boolean",
            Self::Byte => "byte",
            Self::Int16 => "int16",
            Self::Uint16 => "uint16",
            Self::Int32 => "int32",
            Self::Uint32 => "uint32",
            Self::Int64 => "int64",
            Self::Uint64 => "uint64",
            Self::String => "string",
            Self::ByteArray => "byte array",
            Self::Int16Array => "int16 array",
            Self::Uint16Array => "uint16 array",
            Self::Int32Array => "int32 array",
            Self::Uint32Array => "uint32 array",
            Self::Int64Array => "int64 array",
            Self::Uint64Array => "uint64 array",
            Self::StringArray => "string array",
            Self::Hrtime => "hrtime",
            Self::Nvlist => "nvlist",
            Self::NvlistArray => "nvlist array",
            Self::BooleanValue => "boolean_value",
            Self::Int8 => "int8",
            Self::Uint8 => "uint8",
            Self::BooleanArray => "boolean array",
            Self::Int8Array => "int8 array",
            Self::Uint8Array => "uint8 array",
            Self::Double => "double",
        }
    }
}

impl fmt::Display for DataType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The value of a pair.
///
/// Strings are C strings because ZFS does not promise UTF-8 in names, property values or paths.
#[derive(Clone, Debug, PartialEq)]
pub enum NvValue {
    /// [`DataType::Boolean`].
    Boolean,
    /// [`DataType::BooleanValue`].
    BooleanValue(bool),
    /// [`DataType::Byte`].
    Byte(u8),
    /// [`DataType::Int8`].
    Int8(i8),
    /// [`DataType::Uint8`].
    Uint8(u8),
    /// [`DataType::Int16`].
    Int16(i16),
    /// [`DataType::Uint16`].
    Uint16(u16),
    /// [`DataType::Int32`].
    Int32(i32),
    /// [`DataType::Uint32`].
    Uint32(u32),
    /// [`DataType::Int64`].
    Int64(i64),
    /// [`DataType::Uint64`].
    Uint64(u64),
    /// [`DataType::Hrtime`].
    Hrtime(i64),
    /// [`DataType::Double`].
    Double(f64),
    /// [`DataType::String`].
    String(CString),
    /// [`DataType::BooleanArray`].
    BooleanArray(Vec<bool>),
    /// [`DataType::ByteArray`].
    ByteArray(Vec<u8>),
    /// [`DataType::Int8Array`].
    Int8Array(Vec<i8>),
    /// [`DataType::Uint8Array`].
    Uint8Array(Vec<u8>),
    /// [`DataType::Int16Array`].
    Int16Array(Vec<i16>),
    /// [`DataType::Uint16Array`].
    Uint16Array(Vec<u16>),
    /// [`DataType::Int32Array`].
    Int32Array(Vec<i32>),
    /// [`DataType::Uint32Array`].
    Uint32Array(Vec<u32>),
    /// [`DataType::Int64Array`].
    Int64Array(Vec<i64>),
    /// [`DataType::Uint64Array`].
    Uint64Array(Vec<u64>),
    /// [`DataType::StringArray`].
    StringArray(CStrings),
    /// [`DataType::Nvlist`].
    Nvlist(NvList),
    /// [`DataType::NvlistArray`].
    NvlistArray(Vec<NvList>),
}

impl NvValue {
    /// The type of the value.
    pub fn data_type(&self) -> DataType {
        match self {
            Self::Boolean => DataType::Boolean,
            Self::BooleanValue(_) => DataType::BooleanValue,
            Self::Byte(_) => DataType::Byte,
            Self::Int8(_) => DataType::Int8,
            Self::Uint8(_) => DataType::Uint8,
            Self::Int16(_) => DataType::Int16,
            Self::Uint16(_) => DataType::Uint16,
            Self::Int32(_) => DataType::Int32,
            Self::Uint32(_) => DataType::Uint32,
            Self::Int64(_) => DataType::Int64,
            Self::Uint64(_) => DataType::Uint64,
            Self::Hrtime(_) => DataType::Hrtime,
            Self::Double(_) => DataType::Double,
            Self::String(_) => DataType::String,
            Self::BooleanArray(_) => DataType::BooleanArray,
            Self::ByteArray(_) => DataType::ByteArray,
            Self::Int8Array(_) => DataType::Int8Array,
            Self::Uint8Array(_) => DataType::Uint8Array,
            Self::Int16Array(_) => DataType::Int16Array,
            Self::Uint16Array(_) => DataType::Uint16Array,
            Self::Int32Array(_) => DataType::Int32Array,
            Self::Uint32Array(_) => DataType::Uint32Array,
            Self::Int64Array(_) => DataType::Int64Array,
            Self::Uint64Array(_) => DataType::Uint64Array,
            Self::StringArray(_) => DataType::StringArray,
            Self::Nvlist(_) => DataType::Nvlist,
            Self::NvlistArray(_) => DataType::NvlistArray,
        }
    }

    /// The element count the wire carries for the value: 0 for [`NvValue::Boolean`], the length for an array and 1
    /// for anything else.
    pub fn nelem(&self) -> usize {
        match self {
            Self::Boolean => 0,
            Self::BooleanArray(v) => v.len(),
            Self::ByteArray(v) | Self::Uint8Array(v) => v.len(),
            Self::Int8Array(v) => v.len(),
            Self::Int16Array(v) => v.len(),
            Self::Uint16Array(v) => v.len(),
            Self::Int32Array(v) => v.len(),
            Self::Uint32Array(v) => v.len(),
            Self::Int64Array(v) => v.len(),
            Self::Uint64Array(v) => v.len(),
            Self::StringArray(v) => v.len(),
            Self::NvlistArray(v) => v.len(),
            _ => 1,
        }
    }
}

macro_rules! from_scalar {
    ($($t:ty => $variant:ident),* $(,)?) => {
        $(impl From<$t> for NvValue {
            fn from(v: $t) -> Self {
                Self::$variant(v)
            }
        })*
    };
}

from_scalar! {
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
    CString => String,
    NvList => Nvlist,
    Vec<bool> => BooleanArray,
    Vec<i8> => Int8Array,
    Vec<u8> => Uint8Array,
    Vec<i16> => Int16Array,
    Vec<u16> => Uint16Array,
    Vec<i32> => Int32Array,
    Vec<u32> => Uint32Array,
    Vec<i64> => Int64Array,
    Vec<u64> => Uint64Array,
    CStrings => StringArray,
    Vec<NvList> => NvlistArray,
}

/// C strings kept back to back in one buffer, the value of a [`DataType::StringArray`] pair.
///
/// The layout is the one the strings have in a packed pair, so packing and unpacking copy them in one piece.
#[derive(Clone, Default, PartialEq, Eq, Hash)]
pub struct CStrings {
    bytes: Vec<u8>,
    ends: Vec<usize>,
}

impl CStrings {
    /// No strings.
    pub fn new() -> Self {
        Self::default()
    }

    /// The number of strings.
    pub fn len(&self) -> usize {
        self.ends.len()
    }

    /// Whether there are no strings.
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }

    /// The string at `i`.
    pub fn get(&self, i: usize) -> Option<&CStr> {
        let end = *self.ends.get(i)?;
        let start = if i == 0 { 0 } else { self.ends[i - 1] };
        Some(CStr::from_bytes_with_nul(&self.bytes[start..end]).expect("each string ends at its first NUL"))
    }

    /// The strings in order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &CStr> + ExactSizeIterator {
        (0..self.len()).map(|i| self.get(i).expect("in range"))
    }

    /// Appends a string.
    pub fn push(&mut self, s: &CStr) {
        self.bytes.extend_from_slice(s.to_bytes_with_nul());
        self.ends.push(self.bytes.len());
    }

    pub(crate) fn as_bytes_with_nuls(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn iter_bytes(&self) -> impl Iterator<Item = &[u8]> {
        let mut start = 0;
        self.ends.iter().map(move |&end| {
            let s = &self.bytes[start..end - 1];
            start = end;
            s
        })
    }

    pub(crate) fn from_parts(bytes: Vec<u8>, ends: Vec<usize>) -> Self {
        Self { bytes, ends }
    }
}

impl fmt::Debug for CStrings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<S: AsRef<CStr>> FromIterator<S> for CStrings {
    fn from_iter<I: IntoIterator<Item = S>>(iter: I) -> Self {
        let mut strings = Self::new();
        for s in iter {
            strings.push(s.as_ref());
        }
        strings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_round_trips_and_matches_the_header() {
        let expected = [
            (1, "boolean"),
            (2, "byte"),
            (3, "int16"),
            (4, "uint16"),
            (5, "int32"),
            (6, "uint32"),
            (7, "int64"),
            (8, "uint64"),
            (9, "string"),
            (10, "byte array"),
            (11, "int16 array"),
            (12, "uint16 array"),
            (13, "int32 array"),
            (14, "uint32 array"),
            (15, "int64 array"),
            (16, "uint64 array"),
            (17, "string array"),
            (18, "hrtime"),
            (19, "nvlist"),
            (20, "nvlist array"),
            (21, "boolean_value"),
            (22, "int8"),
            (23, "uint8"),
            (24, "boolean array"),
            (25, "int8 array"),
            (26, "uint8 array"),
            (27, "double"),
        ];
        for (code, name) in expected {
            let ty = DataType::from_code(code).expect("defined code");
            assert_eq!(ty.code(), code);
            assert_eq!(ty.name(), name);
        }
        assert_eq!(DataType::from_code(0), None);
        assert_eq!(DataType::from_code(28), None);
        assert_eq!(DataType::from_code(-1), None);
    }
}
