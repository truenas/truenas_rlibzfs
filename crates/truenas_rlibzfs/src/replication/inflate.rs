// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

const MAX_BITS: usize = 15;
const MAX_LITERALS: usize = 286;
const MAX_DISTANCES: usize = 30;
const FIXED_LITERALS: usize = 288;

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145,
    8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13,
];
const CODE_LENGTH_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InflateError {
    Header,
    Truncated,
    BadBlock,
    BadCode,
    BadDistance,
    TooLong,
    Checksum,
}

struct Bits<'a> {
    input: &'a [u8],
    at: usize,
    buffer: u32,
    count: u32,
}

impl Bits<'_> {
    fn take(&mut self, need: u32) -> Result<u32, InflateError> {
        let mut value = self.buffer;
        while self.count < need {
            let byte = *self.input.get(self.at).ok_or(InflateError::Truncated)?;
            self.at += 1;
            value |= u32::from(byte) << self.count;
            self.count += 8;
        }
        self.buffer = value >> need;
        self.count -= need;
        Ok(value & ((1 << need) - 1))
    }
}

struct Huffman {
    count: [u16; MAX_BITS + 1],
    symbol: [u16; FIXED_LITERALS],
}

impl Huffman {
    /// The code of `lengths`, with how many codes it lacks to be complete, which is negative when it has too many.
    fn new(lengths: &[u8]) -> (Self, i32) {
        let mut code = Self {
            count: [0; MAX_BITS + 1],
            symbol: [0; FIXED_LITERALS],
        };
        for &len in lengths {
            code.count[usize::from(len)] += 1;
        }
        if usize::from(code.count[0]) == lengths.len() {
            return (code, 0);
        }
        let mut left = 1i32;
        for len in 1..=MAX_BITS {
            left = (left << 1) - i32::from(code.count[len]);
            if left < 0 {
                return (code, left);
            }
        }
        let mut offsets = [0u16; MAX_BITS + 1];
        for len in 1..MAX_BITS {
            offsets[len + 1] = offsets[len] + code.count[len];
        }
        for (symbol, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let at = &mut offsets[usize::from(len)];
                code.symbol[usize::from(*at)] = symbol as u16;
                *at += 1;
            }
        }
        (code, left)
    }

    fn decode(&self, bits: &mut Bits<'_>) -> Result<u16, InflateError> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..=MAX_BITS {
            code |= bits.take(1)? as i32;
            let count = i32::from(self.count[len]);
            if code - count < first {
                return Ok(self.symbol[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(InflateError::BadCode)
    }
}

fn push(out: &mut Vec<u8>, limit: usize, bytes: &[u8]) -> Result<(), InflateError> {
    if bytes.len() > limit - out.len() {
        return Err(InflateError::TooLong);
    }
    out.extend_from_slice(bytes);
    Ok(())
}

fn stored(bits: &mut Bits<'_>, out: &mut Vec<u8>, limit: usize) -> Result<(), InflateError> {
    bits.buffer = 0;
    bits.count = 0;
    let header = bits.input.get(bits.at..bits.at + 4).ok_or(InflateError::Truncated)?;
    let len = u16::from_le_bytes([header[0], header[1]]);
    if u16::from_le_bytes([header[2], header[3]]) != !len {
        return Err(InflateError::BadBlock);
    }
    let start = bits.at + 4;
    let data = bits
        .input
        .get(start..start + usize::from(len))
        .ok_or(InflateError::Truncated)?;
    push(out, limit, data)?;
    bits.at = start + usize::from(len);
    Ok(())
}

fn codes(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    limit: usize,
    literals: &Huffman,
    distances: &Huffman,
) -> Result<(), InflateError> {
    loop {
        let symbol = literals.decode(bits)?;
        match symbol {
            0..=255 => push(out, limit, &[symbol as u8])?,
            256 => return Ok(()),
            _ => {
                let at = usize::from(symbol - 257);
                if at >= LENGTH_BASE.len() {
                    return Err(InflateError::BadCode);
                }
                let len = usize::from(LENGTH_BASE[at]) + bits.take(u32::from(LENGTH_EXTRA[at]))? as usize;
                let at = usize::from(distances.decode(bits)?);
                if at >= DISTANCE_BASE.len() {
                    return Err(InflateError::BadCode);
                }
                let distance = usize::from(DISTANCE_BASE[at]) + bits.take(u32::from(DISTANCE_EXTRA[at]))? as usize;
                if distance > out.len() {
                    return Err(InflateError::BadDistance);
                }
                if len > limit - out.len() {
                    return Err(InflateError::TooLong);
                }
                let start = out.len() - distance;
                for i in 0..len {
                    let byte = out[start + i];
                    out.push(byte);
                }
            }
        }
    }
}

fn fixed(bits: &mut Bits<'_>, out: &mut Vec<u8>, limit: usize) -> Result<(), InflateError> {
    let mut lengths = [0u8; FIXED_LITERALS];
    for (symbol, len) in lengths.iter_mut().enumerate() {
        *len = match symbol {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let (literals, _) = Huffman::new(&lengths);
    let (distances, _) = Huffman::new(&[5; MAX_DISTANCES]);
    codes(bits, out, limit, &literals, &distances)
}

fn dynamic(bits: &mut Bits<'_>, out: &mut Vec<u8>, limit: usize) -> Result<(), InflateError> {
    let literal_count = bits.take(5)? as usize + 257;
    let distance_count = bits.take(5)? as usize + 1;
    let length_count = bits.take(4)? as usize + 4;
    if literal_count > MAX_LITERALS || distance_count > MAX_DISTANCES {
        return Err(InflateError::BadCode);
    }
    let mut lengths = [0u8; MAX_LITERALS + MAX_DISTANCES];
    for &symbol in &CODE_LENGTH_ORDER[..length_count] {
        lengths[symbol] = bits.take(3)? as u8;
    }
    let (lencode, left) = Huffman::new(&lengths[..19]);
    if left != 0 {
        return Err(InflateError::BadCode);
    }
    let total = literal_count + distance_count;
    let mut index = 0;
    while index < total {
        let symbol = lencode.decode(bits)?;
        if symbol < 16 {
            lengths[index] = symbol as u8;
            index += 1;
            continue;
        }
        let (len, repeat) = match symbol {
            16 if index == 0 => return Err(InflateError::BadCode),
            16 => (lengths[index - 1], 3 + bits.take(2)? as usize),
            17 => (0, 3 + bits.take(3)? as usize),
            _ => (0, 11 + bits.take(7)? as usize),
        };
        if index + repeat > total {
            return Err(InflateError::BadCode);
        }
        lengths[index..index + repeat].fill(len);
        index += repeat;
    }
    if lengths[256] == 0 {
        return Err(InflateError::BadCode);
    }
    let lone_code = |code: &Huffman, n: usize| n == usize::from(code.count[0]) + usize::from(code.count[1]);
    let (literals, left) = Huffman::new(&lengths[..literal_count]);
    if left < 0 || (left > 0 && !lone_code(&literals, literal_count)) {
        return Err(InflateError::BadCode);
    }
    let (distances, left) = Huffman::new(&lengths[literal_count..total]);
    if left < 0 || (left > 0 && !lone_code(&distances, distance_count)) {
        return Err(InflateError::BadCode);
    }
    codes(bits, out, limit, &literals, &distances)
}

pub(crate) fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in bytes.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// The bytes the zlib stream (RFC 1950) at the start of `input` holds, decoded as zlib's `uncompress` decodes them,
/// after the decoder `puff.c` that zlib carries.
pub(crate) fn inflate(input: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    let [cmf, flg, ..] = *input else {
        return Err(InflateError::Truncated);
    };
    if cmf & 0x0f != 8 || cmf >> 4 > 7 || (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 || flg & 0x20 != 0 {
        return Err(InflateError::Header);
    }
    let mut bits = Bits {
        input,
        at: 2,
        buffer: 0,
        count: 0,
    };
    let mut out = Vec::new();
    loop {
        let last = bits.take(1)?;
        match bits.take(2)? {
            0 => stored(&mut bits, &mut out, limit)?,
            1 => fixed(&mut bits, &mut out, limit)?,
            2 => dynamic(&mut bits, &mut out, limit)?,
            _ => return Err(InflateError::BadBlock),
        }
        if last == 1 {
            break;
        }
    }
    let trailer = input.get(bits.at..bits.at + 4).ok_or(InflateError::Truncated)?;
    if u32::from_be_bytes(trailer.try_into().expect("four bytes")) != adler32(&out) {
        return Err(InflateError::Checksum);
    }
    Ok(out)
}

/// Entry points for the targets in `fuzz/`.
#[cfg(feature = "__fuzz")]
pub mod fuzz {
    /// What [`inflate`](super::inflate) decodes from `input`, at most `limit` bytes, or `None` when it refuses it.
    pub fn inflate(input: &[u8], limit: usize) -> Option<Vec<u8>> {
        super::inflate(input, limit).ok()
    }
}

#[cfg(test)]
mod tests;
