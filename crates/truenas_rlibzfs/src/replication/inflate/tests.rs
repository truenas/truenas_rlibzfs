// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::*;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

const STORED: &str = "7801010500faff68656c6c6f062c0215";
const FIXED: &str = "789c4b040000620062";
const EMPTY: &str = "789c030000000001";
const DYNAMIC: &str = "78da258eed0d8330104357f100a803748e2e1082694e841c4a8e8f76fa1ee9cf67cb7a7e2562612dcc38ab181b022adb\
                       be12a60b0b66ad3d8a94c3b3140c63f5063acf4f67e2606da265e81013e3e2f33f6596b725843275dcc2276b98069c49\
                       62c237cb88a8ebe6c2769bcd07873f697261a49b093148ebd7cccfe8ee5890783df003905242fc";
const DYNAMIC_TEXT: &[u8] = b"The kernel writes a resume token for a receive that broke off: the version, the \
                              checksum, the length and the payload, which zlib compresses at level six before it is \
                              written out in hex. ";
const OVERLAP: &str = "78014b4c4aa42a0400d2741e79";
const ACROSS_BLOCKS: &str = "789cca48cdc9c95728cf2fca49d151c80073aad28af51400000000ffffcbc0210e00ab2310fb";

fn fixed_literals() -> Vec<(u32, u32)> {
    let mut lengths = vec![8; 144];
    lengths.extend([9; 112]);
    lengths.extend([7; 24]);
    lengths.extend([8; 8]);
    canonical(&lengths)
}

#[test]
fn each_kind_of_block_and_match_gives_back_what_was_compressed_into_it() {
    assert_eq!(inflate(&hex(STORED), 5).unwrap(), b"hello");
    assert_eq!(inflate(&hex(FIXED), 1).unwrap(), b"a");
    assert_eq!(inflate(&hex(EMPTY), 0).unwrap(), b"");
    assert_eq!(inflate(&hex(DYNAMIC), DYNAMIC_TEXT.len()).unwrap(), DYNAMIC_TEXT);
    assert_eq!(inflate(&hex(OVERLAP), 80).unwrap(), b"ab".repeat(40));
    assert_eq!(
        inflate(&hex(ACROSS_BLOCKS), 48).unwrap(),
        b"hello world, hello zfs. ".repeat(2)
    );
    let mut base = 3;
    let mut length_codes: Vec<(usize, u32, usize)> = (0..28)
        .map(|code| {
            let extra = if code < 8 { 0 } else { (code - 4) / 4 };
            let entry = (257 + code as usize, extra, base);
            base += 1 << extra;
            entry
        })
        .collect();
    length_codes.push((285, 0, 258));
    let mut base = 1;
    let distance_codes: Vec<(usize, u32, usize)> = (0..30)
        .map(|code| {
            let extra = if code < 4 { 0 } else { (code - 2) / 2 };
            let entry = (code as usize, extra, base);
            base += 1 << extra;
            entry
        })
        .collect();
    let lit = fixed_literals();
    let mut w = Writer::default();
    w.bits(1, 1).bits(1, 2);
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut expected: Vec<u8> = (0..1 << 15).map(|_| random.next() as u8).collect();
    for &byte in &expected {
        w.code(lit[usize::from(byte)]);
    }
    let mut copy =
        |(symbol, bits, base): (usize, u32, usize), extra, (code, distance_bits, distance_base), distance_extra| {
            w.code(lit[symbol])
                .bits(extra, bits)
                .code((code as u32, 5))
                .bits(distance_extra, distance_bits);
            let distance = distance_base + distance_extra as usize;
            for _ in 0..base + extra as usize {
                expected.push(expected[expected.len() - distance]);
            }
        };
    for &length in &length_codes {
        for extra in [0, (1 << length.1) - 1] {
            copy(length, extra, distance_codes[5], 1);
        }
    }
    for &distance in &distance_codes {
        for extra in [0, (1 << distance.1) - 1] {
            copy(length_codes[0], 0, distance, extra);
        }
    }
    w.code(lit[256]);
    assert_eq!(inflate(&w.zlib(&expected), expected.len()).unwrap(), expected);
}

#[test]
fn a_header_that_zlib_refuses_is_refused() {
    let with = |cmf: u8, flg: u8| {
        let mut stream = hex(FIXED);
        stream[0] = cmf;
        stream[1] = flg;
        inflate(&stream, 1)
    };
    let check = |cmf: u8, flg: u8| flg + (31 - ((u16::from(cmf) << 8 | u16::from(flg)) % 31) as u8) % 31;
    assert_eq!(with(0x78, check(0x78, 0x80)).unwrap(), b"a");
    assert_eq!(with(0x08, check(0x08, 0x00)).unwrap(), b"a");
    assert_eq!(with(0x78, 0x9d), Err(InflateError::Header));
    assert_eq!(with(0x79, check(0x79, 0x80)), Err(InflateError::Header));
    assert_eq!(with(0x88, check(0x88, 0x80)), Err(InflateError::Header));
    assert_eq!(with(0x78, check(0x78, 0xa0)), Err(InflateError::Header));
    assert_eq!(inflate(&[0x78], 1), Err(InflateError::Truncated));
    assert_eq!(inflate(&[0x78, 0x9d], 1), Err(InflateError::Header));
}

#[test]
fn a_stored_block_whose_length_is_not_followed_by_its_complement_is_refused() {
    let mut stream = hex(STORED);
    stream[5] ^= 1;
    assert_eq!(inflate(&stream, 5), Err(InflateError::BadBlock));
}

#[test]
fn the_checksum_after_the_data_must_be_its_adler32() {
    assert_eq!(adler32(b"Wikipedia"), 0x11e6_0398);
    assert_eq!(adler32(&vec![0xff; 1 << 20]), 0x8e88_ef11);
    for at in 1..=4 {
        let mut stream = hex(DYNAMIC);
        let len = stream.len();
        stream[len - at] ^= 0x10;
        assert_eq!(
            inflate(&stream, DYNAMIC_TEXT.len()),
            Err(InflateError::Checksum),
            "{at}"
        );
    }
}

#[test]
fn output_past_the_limit_is_refused_and_input_past_the_checksum_ignored() {
    for stream in [STORED, DYNAMIC, OVERLAP] {
        let stream = hex(stream);
        let out = inflate(&stream, usize::MAX).unwrap();
        assert_eq!(inflate(&stream, out.len() - 1), Err(InflateError::TooLong));
        let mut longer = stream.clone();
        longer.extend_from_slice(b"trailing");
        assert_eq!(inflate(&longer, out.len()), Ok(out));
    }
}

#[test]
fn every_stream_cut_short_is_refused_as_truncated() {
    for stream in [STORED, FIXED, DYNAMIC, ACROSS_BLOCKS] {
        let stream = hex(stream);
        for len in 0..stream.len() {
            assert_eq!(inflate(&stream[..len], 1000), Err(InflateError::Truncated), "{len}");
        }
    }
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
    buffer: u64,
    count: u32,
}

impl Writer {
    fn bits(&mut self, value: u32, n: u32) -> &mut Self {
        self.buffer |= u64::from(value) << self.count;
        self.count += n;
        while self.count >= 8 {
            self.out.push(self.buffer as u8);
            self.buffer >>= 8;
            self.count -= 8;
        }
        self
    }

    fn code(&mut self, (code, len): (u32, u32)) -> &mut Self {
        match len {
            0 => self,
            _ => self.bits(code.reverse_bits() >> (32 - len), len),
        }
    }

    fn zlib(&mut self, data: &[u8]) -> Vec<u8> {
        if self.count > 0 {
            self.bits(0, 8 - self.count);
        }
        let mut stream = vec![0x78, 0x01];
        stream.append(&mut self.out);
        stream.extend_from_slice(&adler32(data).to_be_bytes());
        stream
    }
}

fn canonical(lengths: &[u8]) -> Vec<(u32, u32)> {
    let mut count = [0u32; 16];
    for &len in lengths {
        count[usize::from(len)] += 1;
    }
    count[0] = 0;
    let mut next = [0u32; 16];
    let mut code = 0;
    for len in 1..16 {
        code = (code + count[len - 1]) << 1;
        next[len] = code;
    }
    lengths
        .iter()
        .map(|&len| match len {
            0 => (0, 0),
            _ => {
                let code = next[usize::from(len)];
                next[usize::from(len)] += 1;
                (code, u32::from(len))
            }
        })
        .collect()
}

fn code_length_code() -> [u8; 19] {
    let mut lengths = [4; 19];
    lengths[13..16].fill(0);
    lengths
}

fn lengths(n: usize, given: &[(usize, u8)]) -> Vec<u8> {
    let mut lengths = vec![0; n];
    for &(symbol, len) in given {
        lengths[symbol] = len;
    }
    lengths
}

fn dynamic_header(w: &mut Writer, literals: usize, distances: usize, cl: &[u8; 19], symbols: &[(usize, u32, u32)]) {
    w.bits(1, 1).bits(2, 2);
    w.bits((literals - 257) as u32, 5)
        .bits((distances - 1) as u32, 5)
        .bits(15, 4);
    for symbol in CODE_LENGTH_ORDER {
        w.bits(u32::from(cl[symbol]), 3);
    }
    let codes = canonical(cl);
    for &(symbol, extra, bits) in symbols {
        w.code(codes[symbol]).bits(extra, bits);
    }
}

fn each(lengths: &[u8]) -> Vec<(usize, u32, u32)> {
    lengths.iter().map(|&len| (usize::from(len), 0, 0)).collect()
}

fn with_codes(literals: &[u8], distances: &[u8]) -> Result<Vec<u8>, InflateError> {
    let mut w = Writer::default();
    let all: Vec<u8> = [literals, distances].concat();
    dynamic_header(
        &mut w,
        literals.len(),
        distances.len(),
        &code_length_code(),
        &each(&all),
    );
    let (lit, dist) = (canonical(literals), canonical(distances));
    w.code(lit[usize::from(b'a')])
        .code(lit[257])
        .code(dist[0])
        .code(lit[256]);
    inflate(&w.zlib(b"aaaa"), 100)
}

#[test]
fn an_incomplete_code_is_taken_only_as_a_lone_code_of_one_bit_as_zlib_takes_it() {
    let literals = lengths(258, &[(usize::from(b'a'), 2), (256, 2), (257, 1)]);
    assert_eq!(with_codes(&literals, &[1]).unwrap(), b"aaaa");
    assert_eq!(with_codes(&literals, &[1, 1]).unwrap(), b"aaaa");
    assert_eq!(with_codes(&literals, &[1, 2]), Err(InflateError::BadCode));
    assert_eq!(with_codes(&literals, &[2, 0, 0, 0]), Err(InflateError::BadCode));
    let incomplete = lengths(258, &[(usize::from(b'a'), 2), (256, 2), (257, 2)]);
    assert_eq!(with_codes(&incomplete, &[1]), Err(InflateError::BadCode));
    let over = lengths(258, &[(usize::from(b'a'), 1), (256, 1), (257, 1)]);
    assert_eq!(with_codes(&over, &[1]), Err(InflateError::BadCode));
    assert_eq!(with_codes(&literals, &[1, 1, 1]), Err(InflateError::BadCode));
    let mut w = Writer::default();
    let lone_end = lengths(257, &[(256, 1)]);
    dynamic_header(
        &mut w,
        257,
        1,
        &code_length_code(),
        &each(&[&lone_end[..], &[0]].concat()),
    );
    w.code((0, 1));
    assert_eq!(inflate(&w.zlib(b""), 0).unwrap(), b"");
}

#[test]
fn a_code_length_code_must_be_complete() {
    let mut cl = [0; 19];
    cl[0] = 1;
    let mut w = Writer::default();
    dynamic_header(&mut w, 257, 1, &cl, &[]);
    w.bits(0, 32);
    assert_eq!(inflate(&w.zlib(b""), 0), Err(InflateError::BadCode));
}

#[test]
fn a_repeated_length_needs_a_length_before_it_and_room_after_it() {
    let cl = code_length_code();
    let fill = |w: &mut Writer, symbols: &[(usize, u32, u32)]| {
        dynamic_header(w, 257, 1, &cl, symbols);
        let lit = canonical(&lengths(257, &[(usize::from(b'a'), 1), (256, 1)]));
        w.code(lit[usize::from(b'a')]).code(lit[256]);
        inflate(&w.zlib(b"a"), 1)
    };
    let a_and_rest = [
        &[(0, 0, 0); 97][..],
        &[(1, 0, 0), (18, 127, 7), (18, 9, 7), (1, 0, 0), (0, 0, 0)],
    ]
    .concat();
    assert_eq!(fill(&mut Writer::default(), &a_and_rest).unwrap(), b"a");
    let first = [&[(16, 0, 2)][..], &a_and_rest[3..]].concat();
    assert_eq!(fill(&mut Writer::default(), &first), Err(InflateError::BadCode));
    let past = [&a_and_rest[..a_and_rest.len() - 1], &[(16, 0, 2)]].concat();
    assert_eq!(fill(&mut Writer::default(), &past), Err(InflateError::BadCode));
}

#[test]
fn a_block_without_an_end_or_with_more_codes_than_deflate_has_is_refused() {
    let literals = lengths(258, &[(usize::from(b'a'), 1), (257, 1)]);
    assert_eq!(with_codes(&literals, &[1, 1]), Err(InflateError::BadCode));
    for (literals, distances) in [(287, 1), (257, 31)] {
        let mut w = Writer::default();
        let lengths = lengths(literals + distances, &[(usize::from(b'a'), 1), (256, 1)]);
        dynamic_header(&mut w, literals, distances, &code_length_code(), &each(&lengths));
        let lit = canonical(&lengths[..literals]);
        w.code(lit[usize::from(b'a')]).code(lit[256]);
        assert_eq!(
            inflate(&w.zlib(b"a"), 1),
            Err(InflateError::BadCode),
            "{literals} {distances}"
        );
    }
}

#[test]
fn the_reserved_block_type_and_the_fixed_codes_deflate_leaves_unused_are_refused() {
    let mut w = Writer::default();
    w.bits(1, 1).bits(3, 2);
    assert_eq!(inflate(&w.zlib(b""), 0), Err(InflateError::BadBlock));
    let lit = fixed_literals();
    let mut w = Writer::default();
    w.bits(1, 1).bits(1, 2).code(lit[286]).bits(0, 16);
    assert_eq!(inflate(&w.zlib(b""), 10), Err(InflateError::BadCode));
    let mut w = Writer::default();
    w.bits(1, 1)
        .bits(1, 2)
        .code(lit[usize::from(b'a')])
        .code(lit[257])
        .code((30, 5))
        .bits(0, 16);
    assert_eq!(inflate(&w.zlib(b"aaaa"), 10), Err(InflateError::BadCode));
}

#[test]
fn a_match_that_reaches_back_past_the_start_is_refused() {
    let lit = fixed_literals();
    let mut w = Writer::default();
    w.bits(1, 1)
        .bits(1, 2)
        .code(lit[usize::from(b'a')])
        .code(lit[257])
        .code((1, 5))
        .code(lit[256]);
    assert_eq!(inflate(&w.zlib(b"aaaa"), 10), Err(InflateError::BadDistance));
    let mut w = Writer::default();
    w.bits(1, 1)
        .bits(1, 2)
        .code(lit[usize::from(b'a')])
        .code(lit[257])
        .code((0, 5))
        .code(lit[256]);
    assert_eq!(inflate(&w.zlib(b"aaaa"), 10).unwrap(), b"aaaa");
}

struct Oracle(PathBuf);

impl Oracle {
    fn find() -> Option<Self> {
        if let Some(path) = std::env::var_os("TRUENAS_RLIBZFS_ZORACLE") {
            return Some(Self(path.into()));
        }
        assert!(
            std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_ZORACLE").is_none(),
            "TRUENAS_RLIBZFS_REQUIRE_ZORACLE is set but TRUENAS_RLIBZFS_ZORACLE is not"
        );
        eprintln!("skipped: TRUENAS_RLIBZFS_ZORACLE does not name a zoracle binary");
        None
    }

    fn batch(&self, mode: &str, requests: &[(Vec<u32>, Vec<u8>)]) -> Vec<(i32, Vec<u8>)> {
        let mut child = Command::new(&self.0)
            .arg(mode)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap_or_else(|e| panic!("cannot run {}: {e}", self.0.display()));
        let mut input = Vec::new();
        for (numbers, bytes) in requests {
            for n in numbers {
                input.extend_from_slice(&n.to_le_bytes());
            }
            input.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            input.extend_from_slice(bytes);
        }
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let mut out = Vec::new();
        child.stdout.take().unwrap().read_to_end(&mut out).unwrap();
        assert!(child.wait().unwrap().success(), "zoracle {mode} failed");
        writer.join().unwrap().unwrap();
        let mut answers = Vec::new();
        let mut at = 0;
        while at < out.len() {
            let status = i32::from_le_bytes(out[at..at + 4].try_into().unwrap());
            let len = u32::from_le_bytes(out[at + 4..at + 8].try_into().unwrap()) as usize;
            answers.push((status, out[at + 8..at + 8 + len].to_vec()));
            at += 8 + len;
        }
        assert_eq!(answers.len(), requests.len());
        answers
    }
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn sample(random: &mut Random) -> Vec<u8> {
    let len = match random.below(8) {
        0 | 1 => random.below(16),
        2..=4 => random.below(300),
        5 | 6 => random.below(20_000),
        _ => 65_536 + random.below(4_000),
    };
    let alphabet = 1 + random.below(255);
    let mut data = Vec::with_capacity(len);
    while data.len() < len {
        if !data.is_empty() && random.below(3) == 0 {
            let back = 1 + random.below(data.len().min(40_000));
            let run = (3 + random.below(300)).min(len - data.len());
            let start = data.len() - back;
            for i in 0..run {
                data.push(data[start + i]);
            }
        } else {
            data.push(random.below(alphabet) as u8);
        }
    }
    data
}

#[test]
fn inflate_takes_and_refuses_what_zlibs_uncompress_takes_and_refuses() {
    let Some(oracle) = Oracle::find() else {
        return;
    };
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let data: Vec<Vec<u8>> = (0..200).map(|_| sample(&mut random)).collect();
    let requests: Vec<(Vec<u32>, Vec<u8>)> = data
        .iter()
        .enumerate()
        .map(|(i, d)| (vec![(i % 10) as u32, (i / 10 % 5) as u32], d.clone()))
        .collect();
    let streams = oracle.batch("deflate", &requests);
    let mut cases = Vec::new();
    for ((_, stream), data) in streams.iter().zip(&data) {
        cases.push((data.len(), stream.clone()));
        if !data.is_empty() {
            cases.push((data.len() - 1, stream.clone()));
        }
        for _ in 0..8 {
            let mut bad = stream.clone();
            match random.below(3) {
                0 => {
                    let at = random.below(bad.len());
                    bad[at] ^= 1 << random.below(8);
                }
                1 => bad.truncate(random.below(bad.len())),
                _ => {
                    let at = 2 + random.below(bad.len() - 2);
                    bad[at] = random.next() as u8;
                }
            }
            cases.push((data.len() + random.below(2), bad));
        }
    }
    cases.retain(|(limit, _)| *limit > 0);
    let requests: Vec<(Vec<u32>, Vec<u8>)> = cases
        .iter()
        .map(|(limit, stream)| (vec![*limit as u32], stream.clone()))
        .collect();
    let answers = oracle.batch("inflate", &requests);
    let mut refused = 0;
    for ((limit, stream), (status, out)) in cases.iter().zip(answers) {
        let ours = inflate(stream, *limit);
        match ours {
            Ok(ours) => assert_eq!((status, &ours), (0, &out), "{limit} {stream:02x?}"),
            Err(e) => {
                refused += 1;
                assert_ne!(
                    status, 0,
                    "zlib took what inflate refused as {e:?}: {limit} {stream:02x?}"
                );
            }
        }
    }
    assert!(refused > cases.len() / 4, "{refused} of {}", cases.len());
}
