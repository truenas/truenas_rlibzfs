// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Reads any input as a sequence of streams: begin records, compound headers and the end records that close them,
//! and the records of each substream.

#![no_main]

use libfuzzer_sys::fuzz_target;
use truenas_rlibzfs::fuzz::replication::walk;

fuzz_target!(|data: &[u8]| walk(data));
