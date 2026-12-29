// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicUsize, Ordering};

use truenas_nvpair::NvValue;

use super::*;
use crate::testing::fake;

fn record(time: u64, payload: usize) -> NvList {
    let mut list = NvList::new();
    list.push("history time", NvValue::Uint64(time)).unwrap();
    list.push_string("history command", &"x".repeat(payload)).unwrap();
    list
}

fn packed(records: &[NvList]) -> Vec<u8> {
    let mut out = Vec::new();
    for record in records {
        let bytes = record.pack_native().unwrap();
        out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        out.extend_from_slice(&bytes);
    }
    out
}

fn time(record: &NvList) -> u64 {
    record.lookup::<u64>("history time").unwrap()
}

fn failing_pool(log: Vec<u8>, failing: Option<usize>) -> ZfsDevice {
    let calls = AtomicUsize::new(0);
    fake(move |ioc, cmd, _, dst| {
        assert_eq!(ioc, Ioc::PoolGetHistory);
        let call = calls.fetch_add(1, Ordering::Relaxed);
        assert!(call < 10, "the history was read without end");
        if Some(call) == failing {
            return Err(Errno::EIO);
        }
        let offset = cmd.zc_history_offset as usize;
        let len = (cmd.zc_history_len as usize).min(log.len().saturating_sub(offset));
        dst[..len].copy_from_slice(&log[offset..offset + len]);
        cmd.zc_history_offset += len as u64;
        cmd.zc_history_len = len as u64;
        Ok(())
    })
}

fn pool(log: Vec<u8>) -> ZfsDevice {
    failing_pool(log, None)
}

fn from(pool: &str, offset: u64) -> PoolHistoryArgs<'_> {
    PoolHistoryArgs { pool, offset }
}

#[test]
fn a_history_that_ends_inside_a_record_is_an_error_after_its_whole_records() {
    let mut log = packed(&[record(0, 10), record(1, 10), record(2, 10)]);
    log.truncate(log.len() - 3);
    let dev = pool(log);
    let got: Vec<Result<u64, Error>> = dev
        .pool_history(&from("tank", 0))
        .unwrap()
        .map(|r| r.map(|r| time(&r)))
        .collect();
    assert!(
        matches!(got[..], [Ok(0), Ok(1), Err(Error::BadReply { .. })]),
        "{got:?}"
    );
}

#[test]
fn a_history_resumes_from_the_offset_of_the_first_record_not_returned() {
    let records: Vec<NvList> = (0..6).map(|i| record(i, 40_000)).collect();
    let dev = pool(packed(&records));
    let mut history = dev.pool_history(&from("tank", 0)).unwrap();
    let first: Vec<u64> = history.by_ref().take(4).map(|r| time(&r.unwrap())).collect();
    assert_eq!(first, [0, 1, 2, 3]);
    let rest: Vec<u64> = dev
        .pool_history(&from("tank", history.offset()))
        .unwrap()
        .map(|r| time(&r.unwrap()))
        .collect();
    assert_eq!(rest, [4, 5]);
}

#[test]
fn a_read_that_fails_leaves_the_offset_at_the_first_record_not_returned() {
    let records: Vec<NvList> = (0..6).map(|i| record(i, 40_000)).collect();
    let dev = failing_pool(packed(&records), Some(1));
    let mut history = dev.pool_history(&from("tank", 0)).unwrap();
    let got: Vec<Result<u64, Option<Errno>>> = history
        .by_ref()
        .map(|r| r.map(|r| time(&r)).map_err(|e| e.errno()))
        .collect();
    assert_eq!(got, [Ok(0), Ok(1), Ok(2), Err(Some(Errno::EIO))]);
    let rest: Vec<u64> = pool(packed(&records))
        .pool_history(&from("tank", history.offset()))
        .unwrap()
        .map(|r| time(&r.unwrap()))
        .collect();
    assert_eq!(rest, [3, 4, 5]);
}
