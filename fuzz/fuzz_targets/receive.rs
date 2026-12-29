// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Receives any input as a stream into a fake kernel's `pool/dst`, which has a snapshot and a filesystem beneath it,
//! or into a snapshot of it, forced and resumable as the first byte says. When that byte says so, the rest of the input
//! picks the streams of a compound one.

#![no_main]

use libfuzzer_sys::fuzz_target;
use truenas_rlibzfs::fuzz::replication::{compound, receive};

fuzz_target!(|data: &[u8]| {
    let Some((&flags, stream)) = data.split_first() else {
        return;
    };
    let target = if flags & 4 != 0 { "pool/dst@b" } else { "pool/dst" };
    let (force, resumable) = (flags & 1 != 0, flags & 2 != 0);
    match flags & 8 != 0 {
        true => receive(&compound(stream), target, force, resumable),
        false => receive(stream, target, force, resumable),
    }
});
