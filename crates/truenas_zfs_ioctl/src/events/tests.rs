// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::Mutex;

use super::*;
use crate::testing::{fake, put_nvlist};

fn queue(answers: Vec<Result<u64, Errno>>) -> ZfsDevice {
    let answers = Mutex::new(answers.into_iter());
    fake(move |ioc, cmd, _, dst| {
        assert_eq!(ioc, Ioc::EventsNext);
        let mut event = NvList::new();
        event
            .push("eid", answers.lock().unwrap().next().unwrap_or(Err(Errno::ENOENT))?)
            .unwrap();
        put_nvlist(cmd, dst, &event)
    })
}

fn read(dev: &ZfsDevice, blocking: bool, reads: usize) -> Vec<Result<u64, Option<Errno>>> {
    let mut events = dev.events().unwrap();
    events.set_blocking(blocking);
    events
        .take(reads)
        .map(|event| {
            event
                .map(|e| e.list.lookup::<u64>("eid").unwrap())
                .map_err(|e| e.errno())
        })
        .collect()
}

#[test]
fn a_stream_ends_after_its_first_error_and_goes_on_after_a_signal() {
    let refused = queue(vec![Err(Errno::EPERM), Err(Errno::EPERM), Ok(1)]);
    assert_eq!(read(&refused, false, 3), [Err(Some(Errno::EPERM))]);
    let interrupted = queue(vec![Ok(1), Err(Errno::EINTR), Ok(2), Err(Errno::ESHUTDOWN), Ok(3)]);
    assert_eq!(
        read(&interrupted, true, 5),
        [Ok(1), Err(Some(Errno::EINTR)), Ok(2), Err(Some(Errno::ESHUTDOWN))]
    );
}
