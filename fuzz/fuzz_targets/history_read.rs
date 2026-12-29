// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Reads histories whose records may outgrow the first buffer, from a kernel that ends reads at record ends chosen by
//! the input as the end of a pool's creation records ends one, and checks that each record comes back once, in order.

#![no_main]

use libfuzzer_sys::fuzz_target;
use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::fuzz::history::read;

fuzz_target!(|data: &[u8]| {
    let Some((&count, rest)) = data.split_first() else {
        return;
    };
    let count = usize::from(count % 17);
    let Some((sizes, stops)) = rest.split_at_checked(count * 3) else {
        return;
    };
    let mut log = Vec::new();
    let mut ends = Vec::new();
    let mut pads = Vec::new();
    for (i, size) in sizes.chunks_exact(3).enumerate() {
        let pad = (usize::from(size[0]) | usize::from(size[1]) << 8 | usize::from(size[2]) << 16) & 0x3_ffff;
        let mut list = NvList::new();
        list.push("history time", NvValue::Uint64(i as u64)).unwrap();
        list.push("pad", NvValue::ByteArray(vec![i as u8; pad])).unwrap();
        let packed = list.pack_native().unwrap();
        log.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        log.extend_from_slice(&packed);
        ends.push(log.len() as u64);
        pads.push(pad);
    }
    let stops = stops
        .iter()
        .filter_map(|&k| ends.get(usize::from(k)).copied())
        .collect();
    let records = read(log, stops, count + 1);
    assert_eq!(records.len(), count, "the history did not end after its records");
    for (i, record) in records.into_iter().enumerate() {
        let record = record.unwrap_or_else(|e| panic!("record {i}: {e}"));
        assert_eq!(
            record.lookup::<u64>("history time").ok(),
            Some(i as u64),
            "a record came back out of order"
        );
        match record.get("pad") {
            Some(NvValue::ByteArray(pad)) => assert!(pad.len() == pads[i] && pad.iter().all(|&b| b == i as u8)),
            other => panic!("record {i} has the pad {other:?}"),
        }
    }
});
