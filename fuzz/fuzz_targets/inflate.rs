// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Inflates any input under a limit of 64 times its first byte, and checks that what comes out fits the limit and
//! comes out the same from a zlib stream of stored blocks of it.

#![no_main]

mod zlib;

use libfuzzer_sys::fuzz_target;
use truenas_rlibzfs::fuzz::inflate::inflate;
use zlib::stored;

fuzz_target!(|data: &[u8]| {
    let Some((&scale, input)) = data.split_first() else {
        return;
    };
    let limit = usize::from(scale) << 6;
    if let Some(out) = inflate(input, limit) {
        assert!(out.len() <= limit, "{} bytes past a limit of {limit}", out.len());
        assert_eq!(inflate(&stored(&out), out.len()).as_deref(), Some(&out[..]));
    }
});
