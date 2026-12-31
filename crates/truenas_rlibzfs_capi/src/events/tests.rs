// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_rlibzfs::Errno;
use truenas_rlibzfs::truenas_nvpair::{NvList, NvValue};
use truenas_rlibzfs::truenas_zfs_ioctl::Ioc;
use truenas_zfs_ioctl::testing::{list_of, text as string};

use super::*;
use crate::testing::{errno, kernel, last, slice, text};

#[test]
fn an_event_has_its_time_its_class_every_pair_and_what_it_is_about() {
    let list = list_of(&[
        ("eid", 9u64.into()),
        ("class", string("sysevent.fs.zfs.pool_import")),
        ("time", NvValue::Int64Array(vec![1700000000, 5])),
    ]);
    let event = Event {
        eid: 9,
        class: "sysevent.fs.zfs.pool_import".into(),
        time: (1700000000, 5),
        dropped: 3,
        pool: Some("tank".into()),
        pool_guid: Some(4),
        vdev_guid: Some(6),
        vdev_path: Some("/dev/sda1".into()),
        vdev_state: Some(VdevState::Faulted),
        history: Some(HistoryRecord {
            txg: Some(7),
            ..HistoryRecord::default()
        }),
        list: list.clone(),
    };
    let arena = &mut Arena::default();
    let given = event.give(arena);
    assert_eq!((given.eid, given.dropped), (9, 3));
    assert_eq!((given.time_sec, given.time_nsec), (1700000000, 5));
    assert_eq!(text(given.event_class), Some("sysevent.fs.zfs.pool_import"));
    assert_eq!(
        (text(given.pool), text(given.vdev_path)),
        (Some("tank"), Some("/dev/sda1"))
    );
    assert_eq!((given.pool_guid, given.vdev_guid), (4, 6));
    let state = unsafe { given.vdev_state.assume_init() };
    assert_eq!(state, rlibzfs_vdev_state::RLIBZFS_VDEV_STATE_FAULTED);
    assert_eq!(unsafe { &*given.history }.txg, 7);
    let bytes = slice(given.list.bytes.cast(), given.list.size);
    assert_eq!(NvList::unpack(bytes).unwrap(), list);
}

#[test]
fn a_listing_of_events_moves_to_the_place_that_the_number_stands_for() {
    let places = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&places);
    let zfs = kernel(move |ioc, cmd, _, _| {
        if ioc == Ioc::EventsSeek {
            log.lock().unwrap().push(cmd.zc_guid);
        }
        Err(Errno::ENOENT)
    });
    let list = unsafe { rlibzfs_events(&raw const zfs) };
    for place in [RLIBZFS_EVENTS_START, 7, RLIBZFS_EVENTS_END] {
        assert_eq!(unsafe { rlibzfs_events_seek(list, place) }, -1);
        assert_eq!(errno(), Errno::ENOENT.0);
    }
    assert!(unsafe { rlibzfs_events_read(list) }.is_null());
    assert_eq!(errno(), 0);
    unsafe { rlibzfs_events_close(list) };
    assert_eq!(*places.lock().unwrap(), [0, 7, u64::MAX]);
}

#[test]
fn a_record_of_the_history_tells_what_it_lacks_from_zero() {
    let arena = &mut Arena::default();
    let mut other = NvList::new();
    other.push("future", 1u64).unwrap();
    let record = HistoryRecord {
        who: Some(0),
        output_size: Some(0),
        errno: Some(2),
        other: other.clone(),
        ..HistoryRecord::default()
    };
    let given = record.give(arena);
    assert_eq!((given.who, given.output_size, given.errnum), (0, 0, 2));
    assert_eq!((given.time, given.elapsed_ns), (RLIBZFS_NONE, RLIBZFS_NONE));
    let bytes = slice(given.other.bytes.cast(), given.other.size);
    assert_eq!(NvList::unpack(bytes).unwrap(), other);
    assert!(HistoryRecord::default().give(arena).other.bytes.is_null());
}

#[test]
fn a_history_starts_at_its_offset_and_tells_where_it_is() {
    let zfs = kernel(|ioc, cmd, _, _| {
        assert_eq!(ioc, Ioc::PoolGetHistory);
        assert_eq!(cmd.zc_history_offset, 512);
        cmd.zc_history_len = 0;
        Ok(())
    });
    let args = rlibzfs_pool_history_args {
        pool: c"tank".as_ptr(),
        offset: 512,
        include_internal: MaybeUninit::new(false),
    };
    let mut offset = 0;
    unsafe {
        let list = rlibzfs_pool_history(&raw const zfs, &raw const args);
        assert_eq!(rlibzfs_history_offset(list, &raw mut offset), 0);
        assert!(rlibzfs_history_read(list).is_null());
        rlibzfs_history_close(list);
    }
    assert_eq!((offset, errno()), (512, 0));
}

#[test]
fn a_name_that_is_looked_up_is_a_string_to_free() {
    let zfs = kernel(|ioc, cmd, _, _| match (ioc, cmd.zc_obj) {
        (Ioc::DsobjToDsname, 54) => {
            for (place, byte) in cmd.zc_value.iter_mut().zip(b"tank/a\0") {
                *place = *byte;
            }
            Ok(())
        }
        _ => Err(Errno::ENOENT),
    });
    unsafe {
        let name = rlibzfs_resource_name_by_id(&raw const zfs, c"tank".as_ptr(), 54);
        assert_eq!(text(name), Some("tank/a"));
        crate::block::rlibzfs_free(name.cast());
        assert!(rlibzfs_resource_name_by_id(&raw const zfs, c"tank".as_ptr(), 55).is_null());
        assert_eq!(errno(), Errno::ENOENT.0);
        assert!(rlibzfs_error_entry_path(&raw const zfs, c"tank".as_ptr(), std::ptr::null()).is_null());
    }
    assert_eq!(text(last().text), Some("argument entry is not given"));
}
