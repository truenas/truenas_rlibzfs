// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use common::Rng;
use truenas_nvpair::{EncodeError, Endian, NvList, NvValue};

#[test]
fn random_lists_survive_both_byte_orders() {
    for seed in 0..2000 {
        let l = Rng::new(seed).list(3);
        for endian in [Endian::Little, Endian::Big] {
            let bytes = l.pack_native_endian(endian).unwrap();
            assert_eq!(bytes.len(), l.packed_size().unwrap(), "seed {seed}");
            let (back, used) = NvList::unpack_prefix(&bytes).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
            assert_eq!(used, bytes.len(), "seed {seed}");
            assert_eq!(back, l, "seed {seed}");
        }
    }
}

#[test]
fn packing_refuses_nesting_the_kernel_would_refuse() {
    let deep = |levels: usize| {
        let mut l = NvList::new();
        l.add("leaf", 1u64).unwrap();
        for _ in 0..levels {
            let mut outer = NvList::new();
            outer.add("c", NvValue::Nvlist(l)).unwrap();
            l = outer;
        }
        l
    };
    let ok = deep(20).pack_native().unwrap();
    assert_eq!(NvList::unpack(&ok).unwrap(), deep(20));
    assert_eq!(deep(21).pack_native(), Err(EncodeError::TooDeep));
    assert_eq!(deep(21).packed_size(), Err(EncodeError::TooDeep));
    let ok = deep(20).pack_xdr().unwrap();
    assert_eq!(NvList::unpack(&ok).unwrap(), deep(20));
    assert_eq!(deep(21).pack_xdr(), Err(EncodeError::TooDeep));
}
