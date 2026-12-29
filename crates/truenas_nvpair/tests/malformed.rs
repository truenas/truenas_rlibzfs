// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use common::vectors::{chain, malformed, xdr_chain};
use truenas_nvpair::NvList;

#[test]
fn malformed_streams_fail_with_their_error() {
    for case in malformed() {
        assert_eq!(
            NvList::unpack(&case.bytes).map(|_| ()),
            Err(case.error),
            "{}",
            case.name
        );
    }
}

#[test]
fn nesting_at_the_userland_depth_decodes() {
    for stream in [chain(100), xdr_chain(100)] {
        let l = NvList::unpack(&stream).unwrap();
        let mut depth = 0;
        let mut at = &l;
        while let Some(child) = at.lookup_opt::<&NvList>("c").unwrap() {
            depth += 1;
            at = child;
        }
        assert_eq!(depth, 100);
    }
}
