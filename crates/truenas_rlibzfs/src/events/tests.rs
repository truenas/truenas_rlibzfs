// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::Mutex;

use truenas_zfs_ioctl::Errno;
use truenas_zfs_ioctl::testing::{list_of, put_nvlist, text};

use super::*;

fn event(eid: u64, class: Option<&str>) -> NvList {
    let mut event = NvList::new();
    event.push("eid", eid).unwrap();
    if let Some(class) = class {
        event.push_string("class", class).unwrap();
    }
    event.push("time", NvValue::Int64Array(vec![1, 2])).unwrap();
    event
}

#[test]
fn events_end_after_one_that_cannot_be_read_and_go_on_after_a_signal() {
    let answers = Mutex::new(
        vec![
            Ok(event(1, Some("sysevent.fs.zfs.history_event"))),
            Err(Errno::EINTR),
            Ok(event(2, None)),
            Ok(event(3, Some("sysevent.fs.zfs.history_event"))),
        ]
        .into_iter(),
    );
    let zfs = Zfs::fake(move |_, cmd, _, dst| {
        let answer = answers.lock().unwrap().next().unwrap_or(Err(Errno::ENOENT))?;
        put_nvlist(cmd, dst, &answer)
    });
    let mut events = zfs.events().unwrap();
    events.set_blocking(true);
    let got: Vec<Result<u64, Option<Errno>>> = events
        .take(4)
        .map(|event| event.map(|e| e.eid).map_err(|e| e.errno()))
        .collect();
    assert_eq!(got, [Ok(1), Err(Some(Errno::EINTR)), Err(None)]);
}

fn read(list: &NvList) -> Event {
    let list = list.clone();
    let zfs = Zfs::fake(move |_, cmd, _, dst| put_nvlist(cmd, dst, &list));
    zfs.events().unwrap().next().unwrap().unwrap()
}

#[test]
fn an_event_tells_of_its_pool_and_vdev_and_only_one_of_the_history_has_a_record() {
    let mut list = event(1, Some("resource.fs.zfs.statechange"));
    list.push_string("pool", "tank").unwrap();
    for (name, value) in [("pool_guid", 2u64), ("vdev_guid", 3), ("vdev_state", 5)] {
        list.push(name, value).unwrap();
    }
    list.push_string("vdev_path", "/dev/sda1").unwrap();
    list.push("history_txg", 4u64).unwrap();
    let event = read(&list);
    assert_eq!((event.pool.as_deref(), event.pool_guid), (Some("tank"), Some(2)));
    assert_eq!((event.vdev_guid, event.vdev_state), (Some(3), Some(VdevState::Faulted)));
    assert_eq!((event.vdev_path, event.history), (Some("/dev/sda1".into()), None));
    assert_eq!(event.list, list);
}

#[test]
fn an_event_of_the_history_has_each_part_of_its_record_and_nothing_else() {
    let mut list = event(1, Some("sysevent.fs.zfs.history_event"));
    list.push_string("pool", "tank").unwrap();
    let pairs = [
        ("history_time", 2u64.into()),
        ("history_command", text("zpool scrub tank")),
        ("history_who", 3u64.into()),
        ("history_hostname", text("nas")),
        ("history_zone", text("linux")),
        ("history_txg", 4u64.into()),
        ("history_internal_event", 5u64.into()),
        ("history_internal_str", text("atime=0")),
        ("history_internal_name", text("set")),
        ("history_dsname", text("tank/a")),
        ("history_dsid", 6u64.into()),
        ("history_ioctl", text("set_prop")),
        ("history_new", 7u64.into()),
    ];
    for (name, value) in pairs {
        list.push(name, value).unwrap();
    }
    let text = |text: &str| Some(text.to_owned());
    let record = HistoryRecord {
        time: Some(2),
        command: text("zpool scrub tank"),
        who: Some(3),
        host: text("nas"),
        zone: text("linux"),
        txg: Some(4),
        internal_event: Some(5),
        internal_str: text("atime=0"),
        internal_name: text("set"),
        resource: text("tank/a"),
        resource_id: Some(6),
        ioctl: text("set_prop"),
        other: list_of(&[("history_new", 7u64.into())]),
        ..HistoryRecord::default()
    };
    assert_eq!(read(&list).history, Some(record));
}
