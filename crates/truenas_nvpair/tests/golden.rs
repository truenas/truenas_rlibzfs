// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use common::vectors::{self, ARRAYS, EMPTY_ARRAY_XDR, NESTED, ONE_UINT64_BE, ONE_UINT64_LE, ONE_UINT64_XDR};
use common::{hex, list};
use truenas_nvpair::{Endian, NvFlags, NvList, NvValue};

fn check(l: &NvList, endian: Endian, text: &str) {
    let expected = hex(text);
    assert_eq!(l.pack_native_endian(endian).unwrap(), expected);
    assert_eq!(l.packed_size().unwrap(), expected.len());
    assert_eq!(&NvList::unpack(&expected).unwrap(), l);
}

fn check_xdr(l: &NvList, expected: &[u8]) {
    assert_eq!(l.pack_xdr().unwrap(), expected);
    assert_eq!(&NvList::unpack(expected).unwrap(), l);
}

#[test]
fn pair_header_name_padding_and_terminator_are_laid_out_as_written() {
    check(&vectors::one_uint64(), Endian::Little, ONE_UINT64_LE);
}

#[test]
fn big_endian_streams_swap_every_field() {
    check(&vectors::one_uint64(), Endian::Big, ONE_UINT64_BE);
}

#[test]
fn embedded_pairs_follow_the_pair_that_holds_them() {
    check(&vectors::nested(), Endian::Little, NESTED);
}

#[test]
fn arrays_carry_zeroed_slots_and_list_headers() {
    check(&vectors::arrays(), Endian::Little, ARRAYS);
}

#[test]
fn xdr_streams_are_big_endian_words_after_the_header() {
    check_xdr(&vectors::one_uint64(), &hex(ONE_UINT64_XDR));
}

#[test]
fn xdr_counts_four_bytes_it_does_not_write_for_an_empty_array_of_numbers() {
    let l = list(NvFlags::UNIQUE_NAME, vec![("e", NvValue::Uint64Array(Vec::new()))]);
    check_xdr(&l, &hex(EMPTY_ARRAY_XDR));
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[test]
fn xdr_widens_chars_as_libtirpc_does_on_this_architecture() {
    use vectors::{words, xdr, xdr_pair};
    let high = if cfg!(target_arch = "x86_64") { 0xffff_ff00 } else { 0 };
    let l = list(
        NvFlags::UNIQUE_NAME,
        vec![("y", NvValue::Byte(0xab)), ("u", NvValue::Uint8Array(vec![0x80, 1]))],
    );
    let expected = xdr(&[
        xdr_pair(b"y", 2, 1, 32, &words(&[high | 0xab])),
        xdr_pair(b"u", 26, 2, 32, &words(&[2, high | 0x80, 1])),
    ]);
    check_xdr(&l, &expected);
}

#[test]
fn noncanonical_streams_repack_canonically() {
    for case in vectors::noncanonical() {
        let l = NvList::unpack(&case.bytes).unwrap_or_else(|e| panic!("{}: {e}", case.name));
        assert_eq!(l.pack_native().unwrap(), case.canonical, "{}", case.name);
    }
}

#[test]
fn unpack_prefix_stops_at_the_terminator() {
    let mut bytes = hex(ONE_UINT64_LE);
    let used = bytes.len();
    bytes.extend_from_slice(&[0xde, 0xad]);
    assert_eq!(NvList::unpack_prefix(&bytes).unwrap(), (vectors::one_uint64(), used));
    let xdr = hex(EMPTY_ARRAY_XDR);
    assert_eq!(NvList::unpack_prefix(&xdr).unwrap().1, xdr.len() - 4);
}
