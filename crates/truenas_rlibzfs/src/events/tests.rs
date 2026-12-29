// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::Mutex;

use truenas_zfs_ioctl::Errno;
use truenas_zfs_ioctl::testing::put_nvlist;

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
