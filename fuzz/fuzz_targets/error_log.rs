// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Reads error logs of up to four times the first buffer's bookmarks, many of them blocks of one object, from a
//! kernel that copies them out last to first, and checks that each object comes back once and in order.

#![no_main]

use libfuzzer_sys::fuzz_target;
use truenas_rlibzfs::fuzz::errlog::error_log;

fuzz_target!(|data: &[u8]| {
    let Some((count, pattern)) = data.split_first_chunk::<2>() else {
        return;
    };
    if pattern.is_empty() {
        return;
    }
    let count = usize::from(u16::from_le_bytes(*count)) % 40_001;
    let bookmarks: Vec<(u64, u64)> = (0..count)
        .map(|i| {
            let b = pattern[i % pattern.len()];
            (
                u64::from(b >> 4),
                u64::from(b & 0xf) << 8 | (i / pattern.len() % 3) as u64,
            )
        })
        .collect();
    let mut expected = bookmarks.clone();
    expected.sort_unstable();
    expected.dedup();
    let got: Vec<(u64, u64)> = error_log(bookmarks)
        .unwrap()
        .iter()
        .map(|e| (e.objset, e.object))
        .collect();
    assert_eq!(got, expected);
});
