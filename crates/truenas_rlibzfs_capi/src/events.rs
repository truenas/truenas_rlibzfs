// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! The kernel's events, the history of pools and their error logs.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{ErrorEntry, Event, EventSeek, Events, History, HistoryRecord, PoolHistoryArgs, VdevState};

use crate::RLIBZFS_NONE;
use crate::block::Arena;
use crate::call::{answer, close, opened, pointer, result, status, text};
use crate::give::{Give, GiveStruct, array, convert, give, rlibzfs_nvlist};
use crate::handle::{library, rlibzfs};
use crate::listing::{Listing, listing};
use crate::take::{arg, required, take};
use crate::vdev::rlibzfs_vdev_state;

/// For `rlibzfs_events_seek()`: before the oldest event that the kernel keeps.
pub const RLIBZFS_EVENTS_START: u64 = 0;
/// For `rlibzfs_events_seek()`: after the newest event.
pub const RLIBZFS_EVENTS_END: u64 = u64::MAX;

/// An event that the kernel posted: a fault report, whose class starts with `ereport.`, or a notice that something
/// changed, whose class starts with `sysevent.` or `resource.`.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_event {
    /// The event's number, which counts up from 1 since the module was loaded.
    pub eid: u64,
    /// The class, such as `sysevent.fs.zfs.history_event` or `ereport.fs.zfs.checksum`.
    pub event_class: *const c_char,
    /// When the kernel posted it, in seconds since the epoch.
    pub time_sec: i64,
    /// The nanoseconds that come on top of `time_sec`.
    pub time_nsec: i64,
    /// How many events the listing missed just before this one, because the kernel dropped or did not post them.
    pub dropped: u64,
    /// The pool that it is about, or NULL.
    pub pool: *const c_char,
    /// The pool's GUID.
    pub pool_guid: u64,
    /// The GUID of the vdev that it is about.
    pub vdev_guid: u64,
    /// The path of that vdev, or NULL.
    pub vdev_path: *const c_char,
    /// The state that the vdev was in, or 0 for an event that does not say.
    pub vdev_state: MaybeUninit<rlibzfs_vdev_state>,
    /// The internal record of the pool's history that a `sysevent.fs.zfs.history_event` is about, and otherwise NULL.
    pub history: *const rlibzfs_history_record,
    /// Every pair of the event.
    pub list: rlibzfs_nvlist,
}

impl Give for Event {
    type C = rlibzfs_event;

    fn give(&self, arena: &mut Arena) -> rlibzfs_event {
        let Self {
            eid,
            class,
            time: (time_sec, time_nsec),
            dropped,
            pool,
            pool_guid,
            vdev_guid,
            vdev_path,
            vdev_state,
            history,
            list,
        } = self;
        rlibzfs_event {
            eid: *eid,
            event_class: class.give(arena),
            time_sec: *time_sec,
            time_nsec: *time_nsec,
            dropped: *dropped,
            pool: pool.give(arena),
            pool_guid: pool_guid.give(arena),
            vdev_guid: vdev_guid.give(arena),
            vdev_path: vdev_path.give(arena),
            vdev_state: vdev_state.unwrap_or(VdevState::Unknown).give(arena),
            history: history.give(arena),
            list: list.give(arena),
        }
    }
}

/// A listing of the kernel's events.
#[derive(Debug)]
pub struct rlibzfs_events {
    list: Listing<Events<'static>, Event>,
}

/// Lists the kernel's events, from the oldest that it keeps. After an item that failed with `EINTR` it goes on, and
/// after any other it ends.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_events(zfs: *const rlibzfs) -> *mut rlibzfs_events {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let list = Listing::open(zfs, |zfs| Ok(zfs.events()?))?;
        Ok(rlibzfs_events { list })
    })
}

/// The next event, which lasts until the next read or the close. At the newest event the listing ends, or waits for
/// the next one when it blocks.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_events_read(list: *mut rlibzfs_events) -> *const rlibzfs_event {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { listing(list)?.list.read() })
}

/// Makes `rlibzfs_events_read()` wait for the next event rather than end at the newest, or the other way round. A
/// signal ends the wait with `EINTR`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_events_set_blocking(list: *mut rlibzfs_events, blocking: MaybeUninit<bool>) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        listing(list)?.list.items().set_blocking(arg!(blocking));
        Ok(())
    })
}

/// Goes on after the event with the number, or from `RLIBZFS_EVENTS_START` or `RLIBZFS_EVENTS_END`. It fails with
/// `ENOENT` for an event that the kernel does not keep.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_events_seek(list: *mut rlibzfs_events, eid: u64) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let to = match eid {
            RLIBZFS_EVENTS_START => EventSeek::Start,
            RLIBZFS_EVENTS_END => EventSeek::End,
            eid => EventSeek::After(eid),
        };
        Ok(listing(list)?.list.items().seek(to)?)
    })
}

/// Ends a listing. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_events_close(list: *mut rlibzfs_events) {
    // SAFETY: the caller keeps the header's rules.
    unsafe { close(list) };
}

/// What `rlibzfs_pool_history()` lists.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_pool_history_args {
    /// The pool. It has to be given.
    pub pool: *const c_char,
    /// Where to start: 0, or what `rlibzfs_history_offset()` returned.
    pub offset: u64,
    /// Lists the internal records too.
    pub include_internal: MaybeUninit<bool>,
}

/// A record of a pool's history: a command of the ZFS tools, or an internal record, which is a change that the kernel
/// made or a logged ioctl.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_history_record {
    /// When, in seconds since the epoch.
    pub time: u64,
    /// The command line of a command, or NULL.
    pub command: *const c_char,
    /// The user ID of the caller.
    pub who: u64,
    /// The host's name, or NULL.
    pub host: *const c_char,
    /// The zone's name, or NULL.
    pub zone: *const c_char,
    /// The transaction group of a change.
    pub txg: u64,
    /// The number of a change that a release before feature flags logged.
    pub internal_event: u64,
    /// What a change did, or NULL.
    pub internal_str: *const c_char,
    /// The name of a change, or NULL.
    pub internal_name: *const c_char,
    /// The resource that a change was made to, or NULL.
    pub resource: *const c_char,
    /// That resource's object number.
    pub resource_id: u64,
    /// The name of a logged ioctl, or NULL.
    pub ioctl: *const c_char,
    /// The arguments of a logged ioctl.
    pub input: rlibzfs_nvlist,
    /// What a logged ioctl returned.
    pub output: rlibzfs_nvlist,
    /// The packed size of what a logged ioctl returned when it was too large to log.
    pub output_size: u64,
    /// The error number of a logged ioctl that failed.
    pub errnum: u64,
    /// How long a logged ioctl took, in nanoseconds.
    pub elapsed_ns: u64,
    /// The pairs that have no field here, if there are any.
    pub other: rlibzfs_nvlist,
}

impl Give for HistoryRecord {
    type C = rlibzfs_history_record;

    fn give(&self, arena: &mut Arena) -> rlibzfs_history_record {
        let numbers = [self.output_size, self.errno, self.elapsed_ns];
        let [output_size, errnum, elapsed_ns] = numbers.map(|number| number.map_or(RLIBZFS_NONE, i64::cast_unsigned));
        let other = (!self.other.is_empty()).then(|| self.other.clone()).give(arena);
        convert!(self, arena, HistoryRecord {
            time, command, who, host, zone, txg, internal_event, internal_str, internal_name, resource, resource_id,
            ioctl, input, output;
            output_size, errno, elapsed_ns, other
        } => rlibzfs_history_record { output_size, errnum, elapsed_ns, other })
    }
}

impl GiveStruct for HistoryRecord {}

/// A listing of a pool's history.
#[derive(Debug)]
pub struct rlibzfs_history {
    list: Listing<History<'static>, HistoryRecord>,
}

/// Lists the history of a pool, oldest first. A pool keeps the records of its creation and the latest. It ends after an
/// item that failed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_pool_history(
    zfs: *const rlibzfs,
    args: *const rlibzfs_pool_history_args,
) -> *mut rlibzfs_history {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let args = take!(args, rlibzfs_pool_history_args => PoolHistoryArgs { pool, offset, include_internal });
        let list = Listing::open(zfs, |zfs| Ok(zfs.pool_history(&args)?))?;
        Ok(rlibzfs_history { list })
    })
}

/// The next record, which lasts until the next read or the close.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_history_read(list: *mut rlibzfs_history) -> *const rlibzfs_history_record {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { listing(list)?.list.read() })
}

/// Where the record that comes next starts, for the `offset` of a later listing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_history_offset(list: *mut rlibzfs_history, offset: *mut u64) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe { answer(offset, || Ok(listing(list)?.list.items().offset())) }
}

/// Ends a listing. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_history_close(list: *mut rlibzfs_history) {
    // SAFETY: the caller keeps the header's rules.
    unsafe { close(list) };
}

/// An object of which a pool could not read a block.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_error_entry {
    /// The objset number of the resource, or 0 for the pool's own metadata.
    pub objset: u64,
    /// The object's number within it.
    pub object: u64,
}

give!(ErrorEntry => rlibzfs_error_entry { objset, object });

/// The objects in a pool's error log.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_error_entries {
    /// The objects.
    pub items: *const rlibzfs_error_entry,
    /// How many there are.
    pub count: usize,
}

impl Give for Vec<ErrorEntry> {
    type C = rlibzfs_error_entries;

    fn give(&self, arena: &mut Arena) -> rlibzfs_error_entries {
        let (items, count) = array(self, arena);
        rlibzfs_error_entries { items, count }
    }
}

/// The objects in a pool's error log, each once and in order.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_error_log(zfs: *const rlibzfs, pool: *const c_char) -> *mut rlibzfs_error_entries {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe { Ok(library(zfs)?.error_log(arg!(pool))?) })
}

/// The name that `zpool status -v` shows for an object in a pool's error log: the file's path when its filesystem is
/// mounted, and otherwise the resource's name with the path or the numbers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_error_entry_path(
    zfs: *const rlibzfs,
    pool: *const c_char,
    entry: *const rlibzfs_error_entry,
) -> *mut c_char {
    // SAFETY: the caller keeps the header's rules.
    text(|| unsafe {
        let rlibzfs_error_entry { objset, object } = *required(entry.as_ref()).map_err(|fail| fail.at("entry"))?;
        Ok(library(zfs)?.error_entry_path(arg!(pool), ErrorEntry::new(objset, object))?)
    })
}

/// The name of the resource of a pool that has the objset number.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_resource_name_by_id(
    zfs: *const rlibzfs,
    pool: *const c_char,
    objset: u64,
) -> *mut c_char {
    // SAFETY: the caller keeps the header's rules.
    text(|| unsafe { Ok(library(zfs)?.resource_name_by_id(arg!(pool), objset)?) })
}

/// The path of a file from the root of its filesystem, by its object number.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_object_path(zfs: *const rlibzfs, resource: *const c_char, object: u64) -> *mut c_char {
    // SAFETY: the caller keeps the header's rules.
    text(|| unsafe { Ok(library(zfs)?.object_path(arg!(resource), object)?) })
}

#[cfg(test)]
mod tests;
