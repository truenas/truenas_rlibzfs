// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use common::oracle::Oracle;
use common::{Rng, hex, vectors};
use truenas_nvpair::{DecodeError, NvList};

fn canonical(bytes: &[u8]) -> Vec<u8> {
    NvList::unpack(bytes).unwrap().pack_native().unwrap()
}

#[test]
fn lists_libnvpair_builds_repack_to_its_bytes() {
    let Some(oracle) = Oracle::find() else { return };
    let names = oracle.fixtures();
    assert!(names.len() >= 12, "{names:?}");
    for name in names {
        let bytes = oracle.fixture(&name);
        let l = NvList::unpack(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(l.pack_native().unwrap(), bytes, "{name}");
    }
}

#[test]
fn libnvpair_repacks_what_this_crate_packs_unchanged() {
    let Some(oracle) = Oracle::find() else { return };
    let mut inputs: Vec<Vec<u8>> = [vectors::ONE_UINT64_LE, vectors::NESTED, vectors::ARRAYS]
        .map(hex)
        .into();
    inputs.extend((0..1000).map(|seed| Rng::new(seed).list(3).pack_native().unwrap()));
    for (i, (input, output)) in inputs.iter().zip(oracle.repack(&inputs)).enumerate() {
        assert_eq!(output.as_ref(), Ok(input), "input {i}");
    }
}

#[test]
fn xdr_is_what_libnvpair_packs_and_reads_as_libnvpair_does() {
    let Some(oracle) = Oracle::find() else { return };
    let mut inputs: Vec<Vec<u8>> = oracle.every_fixture();
    inputs.extend(
        [
            vectors::ONE_UINT64_LE,
            vectors::NESTED,
            vectors::ARRAYS,
            vectors::DUPLICATES,
        ]
        .map(hex),
    );
    inputs.extend((0..1000).map(|seed| Rng::new(seed).list(3).pack_native().unwrap()));
    for (i, (input, theirs)) in inputs.iter().zip(oracle.repack_xdr(&inputs)).enumerate() {
        let theirs = theirs.unwrap_or_else(|e| panic!("input {i}: errno {e}"));
        let l = NvList::unpack(input).unwrap();
        assert_eq!(l.pack_xdr().unwrap(), theirs, "input {i}");
        assert_eq!(NvList::unpack(&theirs).unwrap(), l, "input {i}");
    }
}

#[test]
fn libnvpair_refuses_the_malformed_streams() {
    let Some(oracle) = Oracle::find() else { return };
    let cases = vectors::malformed();
    let inputs: Vec<_> = cases.iter().map(|c| c.bytes.clone()).collect();
    for (case, output) in cases.iter().zip(oracle.repack(&inputs)) {
        assert_eq!(output.is_ok(), case.libnvpair_accepts, "{}: {output:?}", case.name);
    }
}

#[test]
fn libnvpair_reads_noncanonical_streams_as_this_crate_does() {
    let Some(oracle) = Oracle::find() else { return };
    let cases = vectors::noncanonical();
    let inputs: Vec<_> = cases.iter().map(|c| c.bytes.clone()).collect();
    for (case, output) in cases.iter().zip(oracle.repack(&inputs)) {
        let output = output.unwrap_or_else(|e| panic!("{}: errno {e}", case.name));
        assert_eq!(canonical(&output), case.canonical, "{}", case.name);
    }
}

fn mutate(rng: &mut Rng, base: &[u8], word: fn(i32) -> [u8; 4]) -> Vec<u8> {
    let mut m = base.to_vec();
    let len = m.len() as u64;
    match rng.below(4) {
        0 => {
            let i = rng.below(len) as usize;
            m[i] = rng.next() as u8;
        }
        1 if len >= 4 => {
            let i = rng.below(len / 4) as usize * 4;
            let edges = [0, 1, -1, 2, 8, 24, 32, 0x7fff, i32::MAX, i32::MIN, len as i32];
            m[i..i + 4].copy_from_slice(&word(edges[rng.below(edges.len() as u64) as usize]));
        }
        2 => m.truncate(rng.below(len) as usize),
        _ => {
            let i = rng.below(len) as usize;
            m[i] ^= 1 << rng.below(8);
        }
    }
    m
}

fn differential(oracle: &Oracle, bases: &[Vec<u8>], word: fn(i32) -> [u8; 4]) {
    let mut rng = Rng::new(0x5eed);
    let mut mutants = Vec::new();
    for base in bases {
        for _ in 0..300 {
            let mut m = mutate(&mut rng, base, word);
            for _ in 0..rng.below(3) {
                if !m.is_empty() {
                    m = mutate(&mut rng, &m, word);
                }
            }
            mutants.push(m);
        }
    }
    let theirs = oracle.repack(&mutants);
    let (mut agreed_ok, mut agreed_err) = (0, 0);
    for (m, theirs) in mutants.iter().zip(theirs) {
        let ours = NvList::unpack(m);
        if m.len() >= 2 && m[..2] == [0, 0] {
            continue;
        }
        if m.len() >= 12 && (m[..2] == [0, 1] || m[0] == 1) && m[4..8] != [0; 4] {
            assert!(
                matches!(ours, Err(DecodeError::UnsupportedVersion { offset: 4, .. })),
                "{m:02x?}"
            );
            continue;
        }
        match (ours, theirs) {
            (Ok(l), Ok(repacked)) => {
                assert_eq!(canonical(&repacked), l.pack_native().unwrap(), "{m:02x?}");
                agreed_ok += 1;
            }
            (Err(DecodeError::UnsupportedVersion { .. }), Ok(repacked)) if m[0] == 1 => assert!(
                matches!(NvList::unpack(&repacked), Err(DecodeError::UnsupportedVersion { .. })),
                "{m:02x?}"
            ),
            (Err(_), Err(_)) => agreed_err += 1,
            (ours, theirs) => panic!("ours {ours:?}, libnvpair {theirs:?}, stream {m:02x?}"),
        }
    }
    assert!(
        agreed_ok > 1000 && agreed_err > 1000,
        "{agreed_ok} accepted, {agreed_err} refused"
    );
}

#[test]
fn mutated_streams_get_the_same_verdict_from_both_decoders() {
    let Some(oracle) = Oracle::find() else { return };
    let mut bases: Vec<Vec<u8>> = [
        vectors::ONE_UINT64_LE,
        vectors::NESTED,
        vectors::ARRAYS,
        vectors::DUPLICATES,
    ]
    .map(hex)
    .into();
    bases.extend(oracle.every_fixture());
    bases.extend((0..40).map(|seed| Rng::new(seed).list(3).pack_native().unwrap()));
    differential(&oracle, &bases, i32::to_le_bytes);
}

#[test]
fn mutated_xdr_streams_get_the_same_verdict_from_both_decoders() {
    let Some(oracle) = Oracle::find() else { return };
    let fixtures: Vec<Vec<u8>> = oracle.every_fixture();
    let mut bases: Vec<Vec<u8>> = oracle.repack_xdr(&fixtures).into_iter().map(Result::unwrap).collect();
    bases.extend(
        vectors::noncanonical()
            .into_iter()
            .filter(|c| c.bytes[0] == 1)
            .map(|c| c.bytes),
    );
    bases.extend((0..40).map(|seed| Rng::new(seed).list(3).pack_xdr().unwrap()));
    differential(&oracle, &bases, i32::to_be_bytes);
}
