// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::testing::fake;

fn pool(bookmarks: Vec<[u64; 4]>, calls: &'static AtomicUsize) -> ZfsDevice {
    fake(move |ioc, cmd, _, dst| {
        assert_eq!(ioc, Ioc::ErrorLog);
        calls.fetch_add(1, Ordering::Relaxed);
        let mut count = cmd.zc_nvlist_dst_size as usize;
        for bookmark in &bookmarks {
            if count == 0 {
                return Err(Errno::ENOMEM);
            }
            count -= 1;
            for (i, word) in bookmark.iter().enumerate() {
                let at = count * BOOKMARK_SIZE + i * 8;
                dst[at..at + 8].copy_from_slice(&word.to_ne_bytes());
            }
        }
        cmd.zc_nvlist_dst_size = count as u64;
        Ok(())
    })
}

#[test]
fn a_log_larger_than_its_buffer_is_read_again_into_one_twice_the_size() {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let dev = pool((0..25_000).map(|i| [1, i, 0, 0]).collect(), &CALLS);
    let got = dev.error_log("tank").unwrap();
    assert_eq!(got.len(), 25_000);
    assert_eq!((got[0].objset, got[0].object), (1, 24_999));
    assert_eq!((got[24_999].objset, got[24_999].object), (1, 0));
    assert_eq!(CALLS.load(Ordering::Relaxed), 3);
}

#[test]
fn each_bookmark_reads_as_the_four_words_the_kernel_copied_out() {
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let dev = pool(vec![[0x100, 5, u64::MAX, 3], [1, 2, 1, 0]], &CALLS);
    let got = dev.error_log("tank").unwrap();
    let want = [
        ErrorBookmark {
            objset: 1,
            object: 2,
            level: 1,
            blkid: 0,
        },
        ErrorBookmark {
            objset: 0x100,
            object: 5,
            level: -1,
            blkid: 3,
        },
    ];
    assert_eq!(got, want);
}
