// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;

use crate::DataType;

/// A pair that [`NvList`](crate::NvList) refuses to hold.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AddError {
    /// The name contains a NUL byte.
    NulInName,
    /// The name with its terminator does not fit the 16-bit size field.
    NameTooLong,
    /// A string value contains a NUL byte.
    NulInString,
}

impl fmt::Display for AddError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NulInName => "nvpair name contains a NUL byte",
            Self::NameTooLong => "nvpair name is longer than 32766 bytes",
            Self::NulInString => "nvpair string value contains a NUL byte",
        })
    }
}

impl std::error::Error for AddError {}

/// Why a typed lookup found no value.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum LookupErrorKind {
    /// No pair has the name.
    Missing,
    /// Pairs have the name but none has the requested type. `found` is the type of the newest of them.
    WrongType {
        /// The requested type.
        expected: DataType,
        /// The type of the newest pair with the name.
        found: DataType,
    },
    /// The string is not UTF-8.
    NotUtf8,
}

/// A typed lookup that found no value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LookupError {
    name: String,
    kind: LookupErrorKind,
}

impl LookupError {
    pub(crate) fn new(name: &[u8], kind: LookupErrorKind) -> Self {
        Self {
            name: String::from_utf8_lossy(name).into_owned(),
            kind,
        }
    }

    /// The name that was looked up, with any invalid UTF-8 replaced.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Why the lookup found no value.
    pub fn kind(&self) -> &LookupErrorKind {
        &self.kind
    }

    /// Whether no pair had the name at all.
    pub fn is_missing(&self) -> bool {
        self.kind == LookupErrorKind::Missing
    }
}

impl fmt::Display for LookupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            LookupErrorKind::Missing => write!(f, "nvpair '{}' is missing", self.name),
            LookupErrorKind::WrongType { expected, found } => {
                write!(f, "nvpair '{}' is {found}, expected {expected}", self.name)
            }
            LookupErrorKind::NotUtf8 => write!(f, "nvpair '{}' is not UTF-8", self.name),
        }
    }
}

impl std::error::Error for LookupError {}

/// A list that cannot be packed.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum EncodeError {
    /// Lists nest deeper than [`KERNEL_MAX_DEPTH`](crate::KERNEL_MAX_DEPTH).
    TooDeep,
    /// A name is longer than [`MAX_NAME_LEN`](crate::MAX_NAME_LEN), or a pair, an element count or the whole stream
    /// exceeds `i32::MAX` bytes.
    TooLarge,
    /// The buffer given to [`NvList::pack_native_into`](crate::NvList::pack_native_into) is shorter than the packed
    /// list.
    BufferTooSmall {
        /// The length of the packed list.
        needed: usize,
    },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooDeep => f.write_str("nvlist nests deeper than the kernel accepts"),
            Self::TooLarge => f.write_str("nvlist is too large to pack"),
            Self::BufferTooSmall { needed } => write!(f, "nvlist needs a buffer of {needed} bytes to pack into"),
        }
    }
}

impl std::error::Error for EncodeError {}

/// A packed list that does not decode.
///
/// Each offset is from the start of the buffer and names the structure that is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodeError {
    /// The buffer ends inside the structure at `offset`.
    Truncated {
        /// Where the structure starts.
        offset: usize,
    },
    /// The header names an encoding other than native (0) and XDR (1).
    UnsupportedEncoding(u8),
    /// The header of a native stream has an endian byte that is neither 0 (big) nor 1 (little).
    BadEndian(u8),
    /// An nvlist header has a version other than 0.
    UnsupportedVersion {
        /// Where the header starts.
        offset: usize,
        /// The version it carries.
        version: i32,
    },
    /// The pair at `offset` declares a size that is negative, too small for its contents or past the buffer.
    BadSize {
        /// Where the pair starts.
        offset: usize,
    },
    /// The pair at `offset` has an empty, unterminated or NUL-holding name.
    BadName {
        /// Where the pair starts.
        offset: usize,
    },
    /// The pair at `offset` has a type code this crate does not know.
    UnknownType {
        /// Where the pair starts.
        offset: usize,
        /// The code it carries.
        code: i32,
    },
    /// The pair at `offset` has an element count its type does not allow.
    BadCount {
        /// Where the pair starts.
        offset: usize,
    },
    /// The pair at `offset` holds an unterminated string or a boolean other than 0 or 1.
    BadValue {
        /// Where the pair starts.
        offset: usize,
    },
    /// Lists nest deeper than [`DECODE_MAX_DEPTH`](crate::DECODE_MAX_DEPTH).
    TooDeep,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { offset } => write!(f, "packed nvlist ends inside the structure at offset {offset}"),
            Self::UnsupportedEncoding(e) => write!(f, "packed nvlist has unsupported encoding {e}"),
            Self::BadEndian(e) => write!(f, "packed nvlist has invalid endian byte {e}"),
            Self::UnsupportedVersion { offset, version } => {
                write!(f, "nvlist at offset {offset} has unsupported version {version}")
            }
            Self::BadSize { offset } => write!(f, "nvpair at offset {offset} has an invalid size"),
            Self::BadName { offset } => write!(f, "nvpair at offset {offset} has an invalid name"),
            Self::UnknownType { offset, code } => write!(f, "nvpair at offset {offset} has unknown type {code}"),
            Self::BadCount { offset } => write!(f, "nvpair at offset {offset} has an invalid element count"),
            Self::BadValue { offset } => write!(f, "nvpair at offset {offset} has an invalid value"),
            Self::TooDeep => f.write_str("packed nvlist nests too deeply"),
        }
    }
}

impl std::error::Error for DecodeError {}
