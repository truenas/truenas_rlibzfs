// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;

use super::{ResourceRefusal, ZfsType, resource_refused};
use crate::error::Error;
use crate::props::ZfsTypes;

/// The longest name, plus one (`ZFS_MAX_DATASET_NAME_LEN`, `include/sys/fs/zfs.h`).
pub(crate) const ZFS_MAX_DATASET_NAME_LEN: usize = 256;
/// How deep a filesystem or volume can nest, which libzfs holds to whatever the module's tunable says
/// (`zfs_max_dataset_nesting`, `module/zcommon/zfs_namecheck.c`).
const MAX_NESTING: usize = 50;
/// The name of the origin's directory and snapshot, which a pool's name leaves room for twice
/// (`ORIGIN_DIR_NAME`, `include/sys/dsl_dir.h`).
const ORIGIN_DIR_NAME: &str = "$ORIGIN";

/// Why a name cannot be that of a filesystem, volume, snapshot or bookmark, in libzfs's words (`zfs_validate_name`,
/// `lib/libzfs/libzfs_dataset.c`, and `entity_namecheck`, `module/zcommon/zfs_namecheck.c`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum NameError {
    /// It is 256 bytes or longer.
    TooLong,
    /// It starts with `/`.
    LeadingSlash,
    /// A part of it is empty, as at `//`, or an `@` or `#` has nothing before or after it.
    EmptyComponent,
    /// It ends with `/`, or has a `/` after its `@` or `#`.
    TrailingSlash,
    /// It holds a character other than an ASCII letter or digit, `-`, `_`, `.`, `:`, a space or `%`.
    InvalidChar(char),
    /// It is a name for a new resource and holds a `%`, which ZFS keeps for its own temporary resources, such as a
    /// receive's `%recv`.
    ReservedPercent,
    /// It holds more than one `@` or `#`.
    MultipleDelimiters,
    /// A part of it is `.`.
    SelfReference,
    /// A part of it is `..`.
    ParentReference,
    /// It holds an `@`, which only a snapshot's name has.
    UnexpectedSnapshotDelimiter,
    /// It is a snapshot's name without an `@`.
    MissingSnapshotDelimiter,
    /// It holds a `#`, which only a bookmark's name has.
    UnexpectedBookmarkDelimiter,
    /// It is a bookmark's name without a `#`.
    MissingBookmarkDelimiter,
    /// It nests 50 levels deep or more.
    TooDeep,
    /// It is a pool's name that does not start with a letter.
    NoLetter,
    /// It is a pool's name that ZFS keeps for a vdev type: `mirror`, `raidz` or `draid`, and for a new pool any
    /// name that starts with one of them or with `spare`, and `log`.
    Reserved,
    /// It ends with a space, which truenas_pylibzfs's `name_is_valid` refuses ([`check_resource_name`],
    /// [`check_pool_name`]).
    TrailingSpace,
}

impl fmt::Display for NameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLong => f.write_str("name is too long"),
            Self::LeadingSlash => f.write_str("leading slash in name"),
            Self::EmptyComponent => f.write_str("empty component or misplaced '@' or '#' delimiter in name"),
            Self::TrailingSlash => f.write_str("trailing slash in name"),
            Self::InvalidChar(c) => write!(f, "invalid character '{c}' in name"),
            Self::ReservedPercent => f.write_str("invalid character % in name"),
            Self::MultipleDelimiters => f.write_str("multiple '@' and/or '#' delimiters in name"),
            Self::SelfReference => f.write_str("self reference, '.' is found in name"),
            Self::ParentReference => f.write_str("parent reference, '..' is found in name"),
            Self::UnexpectedSnapshotDelimiter => f.write_str("snapshot delimiter '@' is not expected here"),
            Self::MissingSnapshotDelimiter => f.write_str("missing '@' delimiter in snapshot name"),
            Self::UnexpectedBookmarkDelimiter => f.write_str("bookmark delimiter '#' is not expected here"),
            Self::MissingBookmarkDelimiter => f.write_str("missing '#' delimiter in bookmark name"),
            Self::TooDeep => f.write_str("maximum name nesting depth exceeded"),
            Self::NoLetter => f.write_str("pool doesn't begin with a letter"),
            Self::Reserved => f.write_str("name is reserved"),
            Self::TrailingSpace => f.write_str("trailing space in name"),
        }
    }
}

impl std::error::Error for NameError {}

/// Checks that `name` can be that of a resource of `kind`, as truenas_pylibzfs's `name_is_valid` checks it: with the
/// rules of `zfs_validate_name` for a resource that exists, which let a `%` through, and refusing a name that ends
/// with a space.
///
/// # Errors
///
/// The first rule that `name` breaks.
pub fn check_resource_name(name: &str, kind: ZfsType) -> Result<(), NameError> {
    match name_error(name, kind.as_types(), false) {
        Some(e) => Err(e),
        None if name.ends_with(' ') => Err(NameError::TrailingSpace),
        None => Ok(()),
    }
}

/// Checks that `name` can be a pool's, as truenas_pylibzfs's `name_is_valid` checks it: with the rules of
/// `zpool_name_valid` for a pool to be created or imported, which keep the names that start with a vdev type's, and
/// refusing a name that ends with a space.
///
/// # Errors
///
/// The first rule that `name` breaks.
pub fn check_pool_name(name: &str) -> Result<(), NameError> {
    match pool_name_error(name, true) {
        Some(e) => Err(e),
        None if name.ends_with(' ') => Err(NameError::TrailingSpace),
        None => Ok(()),
    }
}

/// Why `name` cannot be that of a resource of one of `types`, as `zfs_validate_name` finds it.
pub(crate) fn name_error(name: &str, types: ZfsTypes, new: bool) -> Option<NameError> {
    if !types.contains(ZfsTypes::SNAPSHOT) && name.contains('@') {
        return Some(NameError::UnexpectedSnapshotDelimiter);
    }
    if types == ZfsTypes::SNAPSHOT && !name.contains('@') {
        return Some(NameError::MissingSnapshotDelimiter);
    }
    if !types.contains(ZfsTypes::BOOKMARK) && name.contains('#') {
        return Some(NameError::UnexpectedBookmarkDelimiter);
    }
    if types == ZfsTypes::BOOKMARK && !name.contains('#') {
        return Some(NameError::MissingBookmarkDelimiter);
    }
    if new && name.contains('%') {
        return Some(NameError::ReservedPercent);
    }
    entity_error(name)
}

pub(crate) fn check_name(name: &str, types: ZfsTypes, new: bool) -> Result<(), Error> {
    match name_error(name, types, new) {
        Some(why) => Err(resource_refused(name, ResourceRefusal::BadName(why))),
        None => Ok(()),
    }
}

pub(crate) fn check_new_name(name: &str, types: ZfsTypes) -> Result<(), Error> {
    check_name(name, types, true)?;
    match nests_too_deep(name) {
        true => Err(resource_refused(name, ResourceRefusal::BadName(NameError::TooDeep))),
        false => Ok(()),
    }
}

/// Why `name` cannot be a pool's, as `pool_namecheck` finds it (`module/zcommon/zfs_namecheck.c`), with the names
/// that `zpool_name_valid` keeps for vdev types only when a pool is to be given the name (`new`), as at creation
/// (`lib/libzfs/libzfs_pool.c`).
pub(crate) fn pool_name_error(name: &str, new: bool) -> Option<NameError> {
    if name.len() >= ZFS_MAX_DATASET_NAME_LEN - 2 - 2 * ORIGIN_DIR_NAME.len() {
        return Some(NameError::TooLong);
    }
    if let Some(c) = name.chars().find(|&c| !valid_char(c)) {
        return Some(NameError::InvalidChar(c));
    }
    if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return Some(NameError::NoLetter);
    }
    let reserved = match new {
        true => {
            ["mirror", "raidz", "draid", "spare"]
                .iter()
                .any(|kept| name.starts_with(kept))
                || name == "log"
        }
        false => matches!(name, "mirror" | "raidz" | "draid"),
    };
    reserved.then_some(NameError::Reserved)
}

/// Whether `name` nests too deep for a new filesystem or volume (`dataset_nestcheck`).
pub(crate) fn nests_too_deep(name: &str) -> bool {
    let path = name.split(['@', '#']).next().unwrap_or(name);
    path.matches('/').count() >= MAX_NESTING
}

/// `entity_namecheck`, which checks each part of the name in turn up to its end.
fn entity_error(name: &str) -> Option<NameError> {
    let bytes = name.as_bytes();
    if bytes.len() >= ZFS_MAX_DATASET_NAME_LEN {
        return Some(NameError::TooLong);
    }
    match bytes.first() {
        None => return Some(NameError::EmptyComponent),
        Some(b'/') => return Some(NameError::LeadingSlash),
        Some(_) => {}
    }
    let mut start = 0;
    let mut delimited = false;
    loop {
        let end = bytes[start..]
            .iter()
            .position(|b| matches!(b, b'/' | b'@' | b'#'))
            .map_or(bytes.len(), |at| start + at);
        let last = end == bytes.len();
        if last && bytes[end - 1] == b'/' {
            return Some(NameError::TrailingSlash);
        }
        let part = &name[start..end];
        if let Some(c) = part.chars().find(|&c| !valid_char(c) && c != '%') {
            return Some(NameError::InvalidChar(c));
        }
        if last || bytes[end] == b'/' {
            match part {
                "." => return Some(NameError::SelfReference),
                ".." => return Some(NameError::ParentReference),
                _ => {}
            }
        }
        if !last && bytes[end] != b'/' {
            if delimited {
                return Some(NameError::MultipleDelimiters);
            }
            delimited = true;
        }
        if part.is_empty() {
            return Some(NameError::EmptyComponent);
        }
        if last {
            return None;
        }
        if bytes[end] == b'/' && delimited {
            return Some(NameError::TrailingSlash);
        }
        start = end + 1;
    }
}

fn valid_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | ' ')
}

#[cfg(test)]
mod tests;
