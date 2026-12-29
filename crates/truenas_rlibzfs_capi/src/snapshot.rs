// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Reading snapshots, their holds and the space they take, and bookmarks.

use std::collections::BTreeMap;
use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{Bookmark, SnapshotOrder, SnapshotsArgs, Space};

use crate::block::Arena;
use crate::call::{answer, opened, result};
use crate::give::{Give, GiveStruct, array, give, list, rlibzfs_tristate};
use crate::handle::{library, rlibzfs};
use crate::props::prop_set;
use crate::resource::rlibzfs_resources;
use crate::take::{arg, choice, take};

pub mod change;

/// The order that `rlibzfs_snapshots()` lists snapshots in.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_snapshot_order {
    /// The kernel's, which does not follow the names or when the snapshots were made. Each comes as soon as it is
    /// read.
    RLIBZFS_SNAPSHOT_ORDER_UNSORTED = 0,
    /// Oldest first. The whole list is read before the first one comes.
    RLIBZFS_SNAPSHOT_ORDER_CREATE_TXG = 1,
}

choice!(SnapshotOrder => rlibzfs_snapshot_order {
    Unsorted: RLIBZFS_SNAPSHOT_ORDER_UNSORTED,
    CreateTxg: RLIBZFS_SNAPSHOT_ORDER_CREATE_TXG,
});

/// What `rlibzfs_snapshots()` lists.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_snapshots_args {
    /// The filesystem or volume whose snapshots are listed. It has to be given.
    pub resource: *const c_char,
    /// The names of the properties to read of each, as for `rlibzfs_resource()`.
    pub props: *const *const c_char,
    /// How many there are.
    pub num_props: usize,
    /// Reads every property, whatever `props` names.
    pub all_props: MaybeUninit<bool>,
    /// What else to read of each, as `RLIBZFS_RESOURCE_*` added up.
    pub want: u32,
    /// The first transaction group whose snapshots are listed, or 0.
    pub min_txg: u64,
    /// The last transaction group whose snapshots are listed, or 0 for no last one.
    pub max_txg: u64,
    /// The order.
    pub order: MaybeUninit<rlibzfs_snapshot_order>,
}

/// Lists the snapshots of a filesystem or volume, but not those beneath it. It ends after an item that failed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_snapshots(
    zfs: *const rlibzfs,
    args: *const rlibzfs_snapshots_args,
) -> *mut rlibzfs_resources {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let args = take!(args, rlibzfs_snapshots_args => SnapshotsArgs {
            resource, want, min_txg, max_txg, order;
            props: prop_set(props, num_props, all_props),
        });
        rlibzfs_resources::open(zfs, |zfs| zfs.snapshots(&args))
    })
}

/// What a filesystem's or volume's snapshot was, kept after the snapshot's data is gone, so that an incremental send
/// can start from it.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_bookmark {
    /// The full name, `RESOURCE#BOOKMARK`.
    pub name: *const c_char,
    /// The GUID of the snapshot.
    pub guid: u64,
    /// The transaction group that the snapshot was created in.
    pub createtxg: u64,
    /// When the snapshot was created, in seconds since the epoch.
    pub creation: u64,
    /// The GUID of the snapshot's IV set, or 0 when it is not encrypted.
    pub ivset_guid: u64,
    /// The space that the snapshot referenced, or `RLIBZFS_NONE` when the bookmark does not record it.
    pub referenced: u64,
    /// The logical space that the snapshot referenced, or `RLIBZFS_NONE`.
    pub logical_referenced: u64,
    /// The compression ratio of the snapshot in hundredths, or `RLIBZFS_NONE`.
    pub compress_ratio: u64,
    /// The GUIDs of the snapshots that a redaction bookmark redacts with, or NULL for any other bookmark. Only
    /// `rlibzfs_bookmarks()` reads them.
    pub redact_snaps: *const u64,
    /// How many there are.
    pub num_redact_snaps: usize,
    /// Whether the redaction of a redaction bookmark finished. Only `rlibzfs_bookmarks()` reads it.
    pub redact_complete: rlibzfs_tristate,
}

impl Give for Bookmark {
    type C = rlibzfs_bookmark;

    fn give(&self, arena: &mut Arena) -> rlibzfs_bookmark {
        let Self {
            name,
            guid,
            createtxg,
            creation,
            ivset_guid,
            referenced,
            logical_referenced,
            compress_ratio,
            redact_snaps,
            redact_complete,
        } = self;
        let (redact_snaps, num_redact_snaps) = list(redact_snaps.as_deref(), arena);
        rlibzfs_bookmark {
            name: name.give(arena),
            guid: *guid,
            createtxg: *createtxg,
            creation: *creation,
            ivset_guid: *ivset_guid,
            referenced: referenced.give(arena),
            logical_referenced: logical_referenced.give(arena),
            compress_ratio: compress_ratio.give(arena),
            redact_snaps,
            num_redact_snaps,
            redact_complete: redact_complete.give(arena),
        }
    }
}

impl GiveStruct for Bookmark {}

/// Bookmarks.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_bookmarks {
    /// The bookmarks.
    pub items: *const rlibzfs_bookmark,
    /// How many there are.
    pub count: usize,
}

impl Give for Vec<Bookmark> {
    type C = rlibzfs_bookmarks;

    fn give(&self, arena: &mut Arena) -> rlibzfs_bookmarks {
        let (items, count) = array(self, arena);
        rlibzfs_bookmarks { items, count }
    }
}

/// The bookmarks of a filesystem or volume, oldest first.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_bookmarks(zfs: *const rlibzfs, resource: *const c_char) -> *mut rlibzfs_bookmarks {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe { Ok(library(zfs)?.bookmarks(arg!(resource))?) })
}

/// One bookmark, by its full name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_bookmark(zfs: *const rlibzfs, name: *const c_char) -> *mut rlibzfs_bookmark {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe { Ok(library(zfs)?.bookmark(arg!(name))?) })
}

/// A hold, which keeps a snapshot from being destroyed.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_hold {
    /// The tag.
    pub tag: *const c_char,
    /// When it was placed, in seconds since the epoch.
    pub time: u64,
}

impl Give for (&String, &u64) {
    type C = rlibzfs_hold;

    fn give(&self, arena: &mut Arena) -> rlibzfs_hold {
        rlibzfs_hold {
            tag: self.0.give(arena),
            time: *self.1,
        }
    }
}

/// The holds of a snapshot.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_holds {
    /// The holds, in the order of their tags.
    pub items: *const rlibzfs_hold,
    /// How many there are.
    pub count: usize,
}

struct Holds(BTreeMap<String, u64>);

impl Give for Holds {
    type C = rlibzfs_holds;

    fn give(&self, arena: &mut Arena) -> rlibzfs_holds {
        let (items, count) = array(&self.0, arena);
        rlibzfs_holds { items, count }
    }
}

/// The holds of a snapshot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_snapshot_holds(zfs: *const rlibzfs, snapshot: *const c_char) -> *mut rlibzfs_holds {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe { Ok(Holds(library(zfs)?.snapshot_holds(arg!(snapshot))?)) })
}

/// Space, in bytes.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_space {
    /// The space allocated, as `used` and `written` count it.
    pub used: u64,
    /// The size of the data after compression.
    pub compressed: u64,
    /// The size of the data before compression.
    pub uncompressed: u64,
}

give!(Space => rlibzfs_space { used, compressed, uncompressed });

/// The space written to a filesystem, volume or snapshot since an older snapshot or a bookmark of it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_space_written_since(
    zfs: *const rlibzfs,
    resource: *const c_char,
    since: *const c_char,
    space: *mut rlibzfs_space,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        answer(space, || {
            let read = library(zfs)?.space_written_since(arg!(resource), arg!(since))?;
            Ok(read.give(&mut Arena::default()))
        })
    }
}

/// The space that destroying the snapshots from the first to the last of one filesystem or volume would free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_space_freed_by_destroying(
    zfs: *const rlibzfs,
    first: *const c_char,
    last: *const c_char,
    space: *mut rlibzfs_space,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        answer(space, || {
            let read = library(zfs)?.space_freed_by_destroying(arg!(first), arg!(last))?;
            Ok(read.give(&mut Arena::default()))
        })
    }
}

#[cfg(test)]
mod tests;
