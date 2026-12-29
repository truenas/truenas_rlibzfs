// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::{CStr, CString, c_char};

use truenas_xdr::{Decoder, Encoder, Strictness};

use crate::error::{DecodeError, EncodeError};
use crate::list::{MAX_NAME_LEN, NvFlags, NvPair};
use crate::native::{
    DECODE_MAX_DEPTH, Endian, HEADER_LEN, KERNEL_MAX_DEPTH, NV_VERSION, PAIR_HEADER_LEN, align8, count_ok, elem_size,
    pair_size, value_size,
};
use crate::{CStrings, DataType, NvList, NvValue};

pub(crate) const NV_ENCODE_XDR: u8 = 1;

const INFALLIBLE: &str = "a Vec takes every write of the sizes checked before";

const fn align4(n: usize) -> usize {
    (n + 3) & !3
}

impl NvList {
    /// Packs the list with XDR, as `nvlist_pack(NV_ENCODE_XDR)` does. ZFS keeps vdev labels and the pool
    /// configuration in the MOS in this encoding, and libzfs writes the header of a replication stream in it
    /// (`zfs_send`, `lib/libzfs/libzfs_sendrecv.c`).
    ///
    /// The bytes are those libnvpair packs on this machine:
    ///
    /// - The header names this machine's byte order, though XDR is big-endian throughout and no reader looks.
    /// - A `BYTE`, `INT8` or `UINT8` takes a word, widened as C's `char` is on this machine, the way libtirpc's
    ///   `xdr_char` widens it: sign-extended on x86_64 and zero-extended on aarch64.
    /// - An empty array of numbers counts four bytes in its pair's encoded size, which readers ignore, and in the
    ///   length of the stream, though nothing is written for it (`nvs_xdr_nvp_size`, `module/nvpair/nvpair.c`). The
    ///   stream ends in four zero bytes for each such array.
    ///
    /// [`NvList::unpack`] reads such a stream as libnvpair does, more leniently than a native one. It takes a name or
    /// string up to its first NUL, the low byte or half of the word of a narrow number, and an array whose own count
    /// differs from the pair's, dropping the elements past the pair's count and zeroing those it lacks. It refuses
    /// pairs that between them claim more native size than the whole stream could hold (`NVS_XDR_MAX_LEN`), which
    /// libnvpair checks for each pair alone.
    ///
    /// Lists may nest [`KERNEL_MAX_DEPTH`] deep, as for [`NvList::pack_native`].
    pub fn pack_xdr(&self) -> Result<Vec<u8>, EncodeError> {
        let size = add(HEADER_LEN, list_size(self, 0)?)?;
        let mut out = Out(Encoder::new(Vec::with_capacity(size)));
        out.0
            .get_mut()
            .extend_from_slice(&[NV_ENCODE_XDR, matches!(Endian::NATIVE, Endian::Little).into(), 0, 0]);
        encode_list(&mut out, self);
        let mut buf = out.0.into_inner();
        debug_assert!(buf.len() <= size);
        buf.resize(size, 0);
        Ok(buf)
    }
}

fn add(a: usize, b: usize) -> Result<usize, EncodeError> {
    a.checked_add(b)
        .filter(|&n| n <= i32::MAX as usize)
        .ok_or(EncodeError::TooLarge)
}

/// The size that `nvs_xdr_nvlist` and `nvs_getsize_pairs` give a list, which counts its version, its flags, its pairs
/// and the two zeros that end it.
fn list_size(list: &NvList, depth: usize) -> Result<usize, EncodeError> {
    list.iter()
        .try_fold(16, |size, pair| add(size, pair_xdr_size(pair, depth)?))
}

/// The size `nvs_xdr_nvp_size` gives a pair.
fn pair_xdr_size(pair: &NvPair, depth: usize) -> Result<usize, EncodeError> {
    let name = pair.name().to_bytes();
    let value = pair.value();
    let n = value.nelem();
    if n > i32::MAX as usize || pair_size(name.len() + 1, value_size(value)) > i32::MAX as usize {
        return Err(EncodeError::TooLarge);
    }
    let units = |width: usize| add(4, n.checked_mul(width).ok_or(EncodeError::TooLarge)?);
    let nested = |lists: &[NvList]| {
        lists.iter().try_fold(0, |size, list| {
            if depth >= KERNEL_MAX_DEPTH {
                return Err(EncodeError::TooDeep);
            }
            add(size, list_size(list, depth + 1)?)
        })
    };
    let value_xdr = match value {
        NvValue::Boolean => 0,
        NvValue::BooleanValue(_)
        | NvValue::Byte(_)
        | NvValue::Int8(_)
        | NvValue::Uint8(_)
        | NvValue::Int16(_)
        | NvValue::Uint16(_)
        | NvValue::Int32(_)
        | NvValue::Uint32(_) => 4,
        NvValue::Int64(_) | NvValue::Uint64(_) | NvValue::Hrtime(_) | NvValue::Double(_) => 8,
        NvValue::String(s) => add(4, align4(s.to_bytes().len()))?,
        NvValue::ByteArray(v) => align4(v.len()),
        NvValue::BooleanArray(_)
        | NvValue::Int8Array(_)
        | NvValue::Uint8Array(_)
        | NvValue::Int16Array(_)
        | NvValue::Uint16Array(_)
        | NvValue::Int32Array(_)
        | NvValue::Uint32Array(_) => units(4)?,
        NvValue::Int64Array(_) | NvValue::Uint64Array(_) => units(8)?,
        NvValue::StringArray(v) => v.iter_bytes().map(|s| 4 + align4(s.len())).sum(),
        NvValue::Nvlist(l) => nested(std::slice::from_ref(l))?,
        NvValue::NvlistArray(v) => nested(v)?,
    };
    add(20 + align4(name.len()), value_xdr)
}

struct Out(Encoder<Vec<u8>>);

impl Out {
    fn at(&self) -> usize {
        self.0.get_ref().len()
    }

    fn i32(&mut self, v: i32) {
        self.0.write_i32(v).expect(INFALLIBLE);
    }

    fn u32(&mut self, v: u32) {
        self.0.write_u32(v).expect(INFALLIBLE);
    }

    fn i64(&mut self, v: i64) {
        self.0.write_i64(v).expect(INFALLIBLE);
    }

    fn u64(&mut self, v: u64) {
        self.0.write_u64(v).expect(INFALLIBLE);
    }

    fn xdr_char(&mut self, v: u8) {
        self.i32(i32::from(c_char::from_ne_bytes([v])));
    }

    fn string(&mut self, v: &[u8]) {
        self.0.write_opaque(v).expect(INFALLIBLE);
    }

    fn count(&mut self, n: usize) {
        self.0.write_array_len(n).expect(INFALLIBLE);
    }

    fn counted<T: Copy>(&mut self, v: &[T], put: impl Fn(&mut Self, T)) {
        self.count(v.len());
        for &x in v {
            put(self, x);
        }
    }
}

/// Writes a list as `nvs_xdr_nvlist`, `nvs_encode_pairs` and `nvs_xdr_nvl_fini` do.
fn encode_list(out: &mut Out, list: &NvList) -> usize {
    out.i32(NV_VERSION);
    out.u32(list.flags().bits());
    let unwritten = list.iter().map(|pair| encode_pair(out, pair)).sum();
    out.i32(0);
    out.i32(0);
    unwritten
}

/// Writes a pair as `nvs_xdr_nvpair` and `nvs_xdr_nvp_op` do.
fn encode_pair(out: &mut Out, pair: &NvPair) -> usize {
    let name = pair.name().to_bytes();
    let value = pair.value();
    let start = out.at();
    out.i32(0);
    out.i32(pair_size(name.len() + 1, value_size(value)) as i32);
    out.string(name);
    out.i32(value.data_type().code());
    out.i32(value.nelem() as i32);
    let mut unwritten = 0;
    match value {
        _ if value.nelem() == 0 => {
            if matches!(
                value,
                NvValue::BooleanArray(_)
                    | NvValue::Int8Array(_)
                    | NvValue::Uint8Array(_)
                    | NvValue::Int16Array(_)
                    | NvValue::Uint16Array(_)
                    | NvValue::Int32Array(_)
                    | NvValue::Uint32Array(_)
                    | NvValue::Int64Array(_)
                    | NvValue::Uint64Array(_)
            ) {
                unwritten = 4;
            }
        }
        NvValue::Boolean => {}
        NvValue::BooleanValue(b) => out.i32((*b).into()),
        NvValue::Byte(v) | NvValue::Uint8(v) => out.xdr_char(*v),
        NvValue::Int8(v) => out.xdr_char(*v as u8),
        NvValue::Int16(v) => out.i32((*v).into()),
        NvValue::Uint16(v) => out.u32((*v).into()),
        NvValue::Int32(v) => out.i32(*v),
        NvValue::Uint32(v) => out.u32(*v),
        NvValue::Int64(v) | NvValue::Hrtime(v) => out.i64(*v),
        NvValue::Uint64(v) => out.u64(*v),
        NvValue::Double(v) => out.0.write_f64(*v).expect(INFALLIBLE),
        NvValue::String(s) => out.string(s.to_bytes()),
        NvValue::ByteArray(v) => out.0.write_fixed_opaque(v).expect(INFALLIBLE),
        NvValue::BooleanArray(v) => out.counted(v, |out, b| out.i32(b.into())),
        NvValue::Int8Array(v) => out.counted(v, |out, x| out.xdr_char(x as u8)),
        NvValue::Uint8Array(v) => out.counted(v, Out::xdr_char),
        NvValue::Int16Array(v) => out.counted(v, |out, x| out.i32(x.into())),
        NvValue::Uint16Array(v) => out.counted(v, |out, x| out.u32(x.into())),
        NvValue::Int32Array(v) => out.counted(v, Out::i32),
        NvValue::Uint32Array(v) => out.counted(v, Out::u32),
        NvValue::Int64Array(v) => out.counted(v, Out::i64),
        NvValue::Uint64Array(v) => out.counted(v, Out::u64),
        NvValue::StringArray(v) => v.iter_bytes().for_each(|s| out.string(s)),
        NvValue::Nvlist(l) => unwritten = encode_list(out, l),
        NvValue::NvlistArray(v) => unwritten = v.iter().map(|l| encode_list(out, l)).sum(),
    }
    let len = out.at() - start + unwritten;
    out.0.get_mut()[start..start + 4].copy_from_slice(&(len as i32).to_be_bytes());
    unwritten
}

struct In<'a> {
    d: Decoder<'a>,
    stack: Vec<NvPair>,
    /// The native size that the pairs still to be read may claim between them, which starts at [`max_len`] of the
    /// whole stream, since the pairs of a list that libnvpair packs never claim more. libnvpair bounds each pair
    /// alone, so a stream of pairs that claim padded arrays would cost it memory quadratic in the stream's length.
    budget: usize,
}

impl<'a> In<'a> {
    fn offset(&self) -> usize {
        HEADER_LEN + self.d.position()
    }

    fn word(&mut self, offset: usize) -> Result<u32, DecodeError> {
        self.d.read_u32().map_err(|_| DecodeError::Truncated { offset })
    }

    fn hyper(&mut self, offset: usize) -> Result<u64, DecodeError> {
        self.d.read_u64().map_err(|_| DecodeError::Truncated { offset })
    }

    fn bytes(&mut self, offset: usize, len: usize) -> Result<&'a [u8], DecodeError> {
        self.d
            .read_fixed_opaque(len)
            .map_err(|_| DecodeError::Truncated { offset })
    }

    /// A string that `xdr_string` reads into `room` bytes of a pair, one of them for the NUL it appends.
    fn string(&mut self, offset: usize, room: usize, too_long: DecodeError) -> Result<&'a [u8], DecodeError> {
        let len = self.word(offset)? as usize;
        if len >= room {
            return Err(too_long);
        }
        self.bytes(offset, len)
    }

    /// The elements `xdr_array` reads into a value area of `area` bytes for elements of `size` bytes.
    fn array(&mut self, offset: usize, area: usize, size: usize, width: usize) -> Result<&'a [u8], DecodeError> {
        let count = self.word(offset)? as usize;
        if count > area / size {
            return Err(DecodeError::BadCount { offset });
        }
        self.bytes(offset, count.saturating_mul(width))
    }
}

/// `NVS_XDR_MAX_LEN`: the largest native size a pair may claim with `avail` bytes of the stream left after its two
/// sizes (`nvs_xdr_nvpair`).
fn max_len(avail: usize) -> usize {
    let data = avail.saturating_sub(20);
    pair_size(1, 0) + data * 2 + align4(data / 4)
}

fn until_nul(bytes: &[u8]) -> &[u8] {
    CStr::from_bytes_until_nul(bytes).map_or(bytes, CStr::to_bytes)
}

fn c_string(bytes: &[u8]) -> CString {
    CString::new(bytes)
        .unwrap_or_else(|e| CString::new(&bytes[..e.nul_position()]).expect("the bytes stop before their first NUL"))
}

fn boolean(word: u32, offset: usize) -> Result<bool, DecodeError> {
    match word {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(DecodeError::BadValue { offset }),
    }
}

/// Up to `nelem` elements from the units `xdr_array` read, then zeros for those it did not, as the value area starts
/// zeroed (`nvp_buf_alloc`).
fn elements<const W: usize, T: Clone + Default>(units: &[u8], nelem: usize, f: impl Fn(&[u8; W]) -> T) -> Vec<T> {
    let mut v: Vec<T> = units.as_chunks::<W>().0.iter().take(nelem).map(f).collect();
    v.resize(nelem, T::default());
    v
}

pub(crate) fn unpack_prefix(buf: &[u8]) -> Result<(NvList, usize), DecodeError> {
    let mut r = In {
        d: Decoder::new(&buf[HEADER_LEN..], Strictness::Lenient),
        stack: Vec::new(),
        budget: max_len(buf.len() - HEADER_LEN),
    };
    let version = r.word(HEADER_LEN)? as i32;
    let flags = r.word(HEADER_LEN)?;
    if version != NV_VERSION {
        return Err(DecodeError::UnsupportedVersion {
            offset: HEADER_LEN,
            version,
        });
    }
    let list = decode_list(&mut r, NvFlags::from_bits_retain(flags), 0)?;
    Ok((list, r.offset()))
}

/// Reads a list's pairs as `nvs_decode_pairs` does.
fn decode_list(r: &mut In<'_>, flags: NvFlags, depth: usize) -> Result<NvList, DecodeError> {
    let start = r.stack.len();
    loop {
        let offset = r.offset();
        r.word(offset)?;
        let size = r.word(offset)? as i32;
        if size == 0 {
            return Ok(NvList::from_stack(flags, &mut r.stack, start, depth));
        }
        let pair = decode_pair(r, offset, size, depth)?;
        r.stack.push(pair);
    }
}

/// Reads a pair as `nvs_xdr_nvpair` and `nvs_xdr_nvp_op` read it into a buffer of its native size, then checks it as
/// `i_validate_nvpair` does.
fn decode_pair(r: &mut In<'_>, offset: usize, size: i32, depth: usize) -> Result<NvPair, DecodeError> {
    let bad_size = DecodeError::BadSize { offset };
    let size = usize::try_from(size)
        .ok()
        .filter(|&size| size >= pair_size(1, 0) && size <= max_len(r.d.remaining().len()))
        .ok_or(bad_size.clone())?;
    r.budget = r.budget.checked_sub(size).ok_or(bad_size.clone())?;
    let name = c_string(r.string(offset, size - PAIR_HEADER_LEN, DecodeError::BadName { offset })?);
    if name.as_bytes().len() > MAX_NAME_LEN {
        return Err(DecodeError::BadName { offset });
    }
    let code = r.word(offset)? as i32;
    let nelem = r.word(offset)? as usize;
    let ty = DataType::from_code(code).ok_or(DecodeError::UnknownType { offset, code })?;
    let fixed = Some(nelem)
        .filter(|&n| count_ok(ty, n))
        .and_then(|n| elem_size(ty).checked_mul(n))
        .filter(|&n| n <= i32::MAX as usize)
        .ok_or(DecodeError::BadCount { offset })?;
    let area = size
        .checked_sub(align8(PAIR_HEADER_LEN + name.as_bytes_with_nul().len()))
        .ok_or(DecodeError::BadName { offset })?;
    let (value, used) = if nelem == 0 {
        (empty(ty), 0)
    } else {
        if area < fixed {
            return Err(bad_size);
        }
        decode_value(r, offset, ty, nelem, fixed, area, depth)?
    };
    if area != align8(used) {
        return Err(bad_size);
    }
    Ok(NvPair::new_unchecked(name, value))
}

fn empty(ty: DataType) -> NvValue {
    match ty {
        DataType::BooleanArray => NvValue::BooleanArray(Vec::new()),
        DataType::ByteArray => NvValue::ByteArray(Vec::new()),
        DataType::Int8Array => NvValue::Int8Array(Vec::new()),
        DataType::Uint8Array => NvValue::Uint8Array(Vec::new()),
        DataType::Int16Array => NvValue::Int16Array(Vec::new()),
        DataType::Uint16Array => NvValue::Uint16Array(Vec::new()),
        DataType::Int32Array => NvValue::Int32Array(Vec::new()),
        DataType::Uint32Array => NvValue::Uint32Array(Vec::new()),
        DataType::Int64Array => NvValue::Int64Array(Vec::new()),
        DataType::Uint64Array => NvValue::Uint64Array(Vec::new()),
        DataType::StringArray => NvValue::StringArray(CStrings::new()),
        DataType::NvlistArray => NvValue::NvlistArray(Vec::new()),
        _ => NvValue::Boolean,
    }
}

/// Reads a value of `nelem` elements into a value area of `area` bytes, of which `fixed` bytes do not depend on the
/// stream, and returns it with the size `i_get_value_size` gives it.
fn decode_value(
    r: &mut In<'_>,
    offset: usize,
    ty: DataType,
    nelem: usize,
    fixed: usize,
    area: usize,
    depth: usize,
) -> Result<(NvValue, usize), DecodeError> {
    let value = match ty {
        DataType::Boolean => unreachable!("a boolean has no element"),
        DataType::BooleanValue => NvValue::BooleanValue(boolean(r.word(offset)?, offset)?),
        DataType::Byte => NvValue::Byte(r.word(offset)? as u8),
        DataType::Int8 => NvValue::Int8(r.word(offset)? as u8 as i8),
        DataType::Uint8 => NvValue::Uint8(r.word(offset)? as u8),
        DataType::Int16 => NvValue::Int16(r.word(offset)? as u16 as i16),
        DataType::Uint16 => NvValue::Uint16(r.word(offset)? as u16),
        DataType::Int32 => NvValue::Int32(r.word(offset)? as i32),
        DataType::Uint32 => NvValue::Uint32(r.word(offset)?),
        DataType::Int64 => NvValue::Int64(r.hyper(offset)? as i64),
        DataType::Uint64 => NvValue::Uint64(r.hyper(offset)?),
        DataType::Hrtime => NvValue::Hrtime(r.hyper(offset)? as i64),
        DataType::Double => NvValue::Double(f64::from_bits(r.hyper(offset)?)),
        DataType::String => {
            let s = c_string(r.string(offset, area, DecodeError::BadSize { offset })?);
            let used = s.as_bytes_with_nul().len();
            return Ok((NvValue::String(s), used));
        }
        DataType::ByteArray => NvValue::ByteArray(r.bytes(offset, nelem)?.to_vec()),
        DataType::BooleanArray => NvValue::BooleanArray(
            elements(r.array(offset, area, 4, 4)?, nelem, |w: &[u8; 4]| {
                u32::from_be_bytes(*w)
            })
            .into_iter()
            .map(|w| boolean(w, offset))
            .collect::<Result<_, _>>()?,
        ),
        DataType::Int8Array => {
            NvValue::Int8Array(elements(r.array(offset, area, 1, 4)?, nelem, |w: &[u8; 4]| w[3] as i8))
        }
        DataType::Uint8Array => NvValue::Uint8Array(elements(r.array(offset, area, 1, 4)?, nelem, |w: &[u8; 4]| w[3])),
        DataType::Int16Array => NvValue::Int16Array(elements(r.array(offset, area, 2, 4)?, nelem, |w: &[u8; 4]| {
            i16::from_be_bytes([w[2], w[3]])
        })),
        DataType::Uint16Array => NvValue::Uint16Array(elements(r.array(offset, area, 2, 4)?, nelem, |w: &[u8; 4]| {
            u16::from_be_bytes([w[2], w[3]])
        })),
        DataType::Int32Array => NvValue::Int32Array(elements(r.array(offset, area, 4, 4)?, nelem, |w| {
            i32::from_be_bytes(*w)
        })),
        DataType::Uint32Array => NvValue::Uint32Array(elements(r.array(offset, area, 4, 4)?, nelem, |w| {
            u32::from_be_bytes(*w)
        })),
        DataType::Int64Array => NvValue::Int64Array(elements(r.array(offset, area, 8, 8)?, nelem, |w| {
            i64::from_be_bytes(*w)
        })),
        DataType::Uint64Array => NvValue::Uint64Array(elements(r.array(offset, area, 8, 8)?, nelem, |w| {
            u64::from_be_bytes(*w)
        })),
        DataType::StringArray => {
            let mut room = area - fixed;
            let mut bytes = Vec::with_capacity(room);
            let mut ends = Vec::with_capacity(nelem);
            for _ in 0..nelem {
                let s = until_nul(r.string(offset, room, DecodeError::BadSize { offset })?);
                bytes.extend_from_slice(s);
                bytes.push(0);
                ends.push(bytes.len());
                room -= s.len() + 1;
            }
            let used = fixed + bytes.len();
            return Ok((NvValue::StringArray(CStrings::from_parts(bytes, ends)), used));
        }
        DataType::Nvlist => NvValue::Nvlist(decode_embedded(r, depth)?),
        DataType::NvlistArray => NvValue::NvlistArray(
            (0..nelem)
                .map(|_| decode_embedded(r, depth))
                .collect::<Result<_, _>>()?,
        ),
    };
    Ok((value, fixed))
}

/// Reads an embedded list as `nvs_embedded` and `nvs_xdr_nvlist` do, but refuses a version other than 0, as for a
/// native stream. libnvpair keeps any version, because it checks the version before it has read it.
fn decode_embedded(r: &mut In<'_>, depth: usize) -> Result<NvList, DecodeError> {
    if depth >= DECODE_MAX_DEPTH {
        return Err(DecodeError::TooDeep);
    }
    let offset = r.offset();
    let version = r.word(offset)? as i32;
    let flags = r.word(offset)?;
    if version != NV_VERSION {
        return Err(DecodeError::UnsupportedVersion { offset, version });
    }
    decode_list(r, NvFlags::from_bits_retain(flags).embedded(), depth + 1)
}
