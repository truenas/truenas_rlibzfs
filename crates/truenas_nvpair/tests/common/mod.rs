// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(dead_code, unreachable_pub)]

pub mod oracle;
pub mod vectors;

use std::ffi::CString;

use truenas_nvpair::{NvFlags, NvList, NvValue};

pub fn hex(text: &str) -> Vec<u8> {
    let digits: String = text
        .lines()
        .map(|line| line.split('#').next().unwrap_or(""))
        .flat_map(|line| line.chars().filter(|c| !c.is_whitespace()))
        .collect();
    assert!(digits.len().is_multiple_of(2), "odd number of hex digits");
    (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).expect("hex digit"))
        .collect()
}

pub fn cs(s: &str) -> CString {
    CString::new(s).unwrap()
}

pub fn list(flags: NvFlags, pairs: Vec<(&str, NvValue)>) -> NvList {
    let mut l = NvList::with_flags(flags);
    for (name, value) in pairs {
        l.add(name, value).unwrap();
    }
    l
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn name(&mut self) -> CString {
        let len = 1 + self.below(12) as usize;
        CString::new((0..len).map(|_| b'a' + self.below(26) as u8).collect::<Vec<_>>()).unwrap()
    }

    fn string(&mut self) -> CString {
        let len = self.below(20) as usize;
        CString::new((0..len).map(|_| 1 + self.below(255) as u8).collect::<Vec<_>>()).unwrap()
    }

    fn count(&mut self) -> usize {
        self.below(5) as usize
    }

    pub fn value(&mut self, depth: usize) -> NvValue {
        let kinds = if depth == 0 { 25 } else { 27 };
        match self.below(kinds) {
            0 => NvValue::Boolean,
            1 => NvValue::BooleanValue(self.below(2) == 1),
            2 => NvValue::Byte(self.next() as u8),
            3 => NvValue::Int8(self.next() as i8),
            4 => NvValue::Uint8(self.next() as u8),
            5 => NvValue::Int16(self.next() as i16),
            6 => NvValue::Uint16(self.next() as u16),
            7 => NvValue::Int32(self.next() as i32),
            8 => NvValue::Uint32(self.next() as u32),
            9 => NvValue::Int64(self.next() as i64),
            10 => NvValue::Uint64(self.next()),
            11 => NvValue::Hrtime(self.next() as i64),
            12 => NvValue::Double(f64::from_bits(self.next() & !(0x7ff << 52)) + 1.0),
            13 => NvValue::String(self.string()),
            14 => NvValue::BooleanArray((0..self.count()).map(|_| self.below(2) == 1).collect()),
            15 => NvValue::ByteArray((0..self.count()).map(|_| self.next() as u8).collect()),
            16 => NvValue::Int8Array((0..self.count()).map(|_| self.next() as i8).collect()),
            17 => NvValue::Uint8Array((0..self.count()).map(|_| self.next() as u8).collect()),
            18 => NvValue::Int16Array((0..self.count()).map(|_| self.next() as i16).collect()),
            19 => NvValue::Uint16Array((0..self.count()).map(|_| self.next() as u16).collect()),
            20 => NvValue::Int32Array((0..self.count()).map(|_| self.next() as i32).collect()),
            21 => NvValue::Uint32Array((0..self.count()).map(|_| self.next() as u32).collect()),
            22 => NvValue::Int64Array((0..self.count()).map(|_| self.next() as i64).collect()),
            23 => NvValue::Uint64Array((0..self.count()).map(|_| self.next()).collect()),
            24 => NvValue::StringArray((0..self.count()).map(|_| self.string()).collect()),
            25 => NvValue::Nvlist(self.list(depth - 1)),
            _ => NvValue::NvlistArray((0..self.count()).map(|_| self.list(depth - 1)).collect()),
        }
    }

    pub fn list(&mut self, depth: usize) -> NvList {
        let flags = [NvFlags::NONE, NvFlags::UNIQUE_NAME, NvFlags::UNIQUE_NAME_TYPE][self.below(3) as usize];
        let mut l = NvList::with_flags(flags);
        for _ in 0..self.below(6) {
            let name = self.name();
            let value = self.value(depth);
            l.add_bytes(name.as_bytes(), value).unwrap();
        }
        l
    }
}
