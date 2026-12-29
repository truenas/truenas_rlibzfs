// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CStr;

use crate::error::{DecodeError, EncodeError};
use crate::list::{MAX_NAME_LEN, NvFlags, NvPair};
use crate::xdr::NV_ENCODE_XDR;
use crate::{CStrings, DataType, NvList, NvValue};

/// The byte order of a native stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endian {
    /// Endian byte 1 in the header.
    Little,
    /// Endian byte 0 in the header.
    Big,
}

impl Endian {
    /// The byte order of this machine, which the kernel requires of a native stream it unpacks.
    pub const NATIVE: Self = if cfg!(target_endian = "little") {
        Self::Little
    } else {
        Self::Big
    };
}

/// How deep the kernel lets lists nest when it packs or unpacks them (`nvpair_max_recursion` under `_KERNEL` in
/// `module/nvpair/nvpair.c`). The top-level list is depth 0.
pub const KERNEL_MAX_DEPTH: usize = 20;

/// How deep a decoded stream may nest, the userland `nvpair_max_recursion`.
pub const DECODE_MAX_DEPTH: usize = 100;

const NV_ENCODE_NATIVE: u8 = 0;
pub(crate) const NV_VERSION: i32 = 0;
pub(crate) const HEADER_LEN: usize = 4;
pub(crate) const PAIR_HEADER_LEN: usize = 16;
pub(crate) const NVLIST_T_LEN: usize = 24;
pub(crate) const SLOT_LEN: usize = 8;

pub(crate) const fn align8(n: usize) -> usize {
    (n + 7) & !7
}

pub(crate) const fn pair_size(name_sz: usize, value_sz: usize) -> usize {
    align8(PAIR_HEADER_LEN + name_sz) + align8(value_sz)
}

impl NvList {
    /// Packs the list natively in this machine's byte order, as `nvlist_pack(NV_ENCODE_NATIVE)` does.
    ///
    /// Padding and the pointer slots of the in-memory layout are zero, so a list packs to the bytes libnvpair would
    /// produce for it. Lists may nest [`KERNEL_MAX_DEPTH`] deep.
    pub fn pack_native(&self) -> Result<Vec<u8>, EncodeError> {
        self.pack_native_endian(Endian::NATIVE)
    }

    /// As [`NvList::pack_native`], in the given byte order.
    pub fn pack_native_endian(&self, endian: Endian) -> Result<Vec<u8>, EncodeError> {
        let size = self.packed_size()?;
        let mut w = Writer {
            buf: Vec::with_capacity(size),
            endian,
        };
        encode(&mut w, self);
        debug_assert_eq!(w.buf.len(), size);
        Ok(w.buf)
    }

    /// Packs the list as [`NvList::pack_native`] does into the start of `out`, and returns how many bytes it wrote.
    /// It allocates nothing, so the packed list is only ever where the caller put `out`, such as in `memfd_secret`
    /// memory for a list that carries a key.
    ///
    /// # Errors
    ///
    /// [`EncodeError::BufferTooSmall`] when `out` is shorter than [`NvList::packed_size`], before anything is written,
    /// and the errors of [`NvList::pack_native`].
    pub fn pack_native_into(&self, out: &mut [u8]) -> Result<usize, EncodeError> {
        let size = self.packed_size()?;
        let Some(out) = out.get_mut(..size) else {
            return Err(EncodeError::BufferTooSmall { needed: size });
        };
        let mut w = Writer {
            buf: Slice { buf: out, len: 0 },
            endian: Endian::NATIVE,
        };
        encode(&mut w, self);
        debug_assert_eq!(w.buf.len, size);
        Ok(size)
    }

    /// The length [`NvList::pack_native`] would produce, as `nvlist_size(NV_ENCODE_NATIVE)` computes it.
    pub fn packed_size(&self) -> Result<usize, EncodeError> {
        let size = HEADER_LEN + 8 + pairs_size(self, 0)?;
        if size > i32::MAX as usize {
            return Err(EncodeError::TooLarge);
        }
        Ok(size)
    }

    /// Decodes a native stream in either byte order, or an XDR stream, as `nvlist_unpack` reads the encoding from
    /// the header.
    ///
    /// Bytes after the end of the top-level list are ignored, as `nvlist_unpack` ignores them. A top-level version
    /// other than 0 is refused, although libnvpair keeps it, because the list could not pack it again. An XDR stream
    /// is read as libnvpair reads it, which is more leniently than a native one; see [`NvList::pack_xdr`].
    pub fn unpack(buf: &[u8]) -> Result<NvList, DecodeError> {
        Self::unpack_prefix(buf).map(|(list, _)| list)
    }

    /// As [`NvList::unpack`], also returning how many bytes the stream used, up to the end of its top-level list.
    /// libnvpair writes four zero bytes after that in an XDR stream for each empty array of numbers in it, which the
    /// count leaves out; see [`NvList::pack_xdr`].
    pub fn unpack_prefix(buf: &[u8]) -> Result<(NvList, usize), DecodeError> {
        if buf.len() < HEADER_LEN + 8 {
            return Err(DecodeError::Truncated { offset: 0 });
        }
        match buf[0] {
            NV_ENCODE_NATIVE => {}
            NV_ENCODE_XDR => return crate::xdr::unpack_prefix(buf),
            encoding => return Err(DecodeError::UnsupportedEncoding(encoding)),
        }
        let endian = match buf[1] {
            1 => Endian::Little,
            0 => Endian::Big,
            e => return Err(DecodeError::BadEndian(e)),
        };
        let mut r = Reader {
            buf,
            pos: HEADER_LEN + 8,
            endian,
            stack: Vec::new(),
        };
        let version = r.i32_at(HEADER_LEN);
        if version != NV_VERSION {
            return Err(DecodeError::UnsupportedVersion {
                offset: HEADER_LEN,
                version,
            });
        }
        let flags = NvFlags::from_bits_retain(r.u32_at(HEADER_LEN + 4));
        let list = decode_list(&mut r, flags, 0)?;
        Ok((list, r.pos))
    }
}

pub(crate) fn elem_size(ty: DataType) -> usize {
    match ty {
        DataType::Boolean | DataType::String => 0,
        DataType::Byte | DataType::Int8 | DataType::Uint8 => 1,
        DataType::ByteArray | DataType::Int8Array | DataType::Uint8Array => 1,
        DataType::Int16 | DataType::Uint16 | DataType::Int16Array | DataType::Uint16Array => 2,
        DataType::Int32 | DataType::Uint32 | DataType::Int32Array | DataType::Uint32Array => 4,
        DataType::BooleanValue | DataType::BooleanArray => 4,
        DataType::Int64 | DataType::Uint64 | DataType::Int64Array | DataType::Uint64Array => 8,
        DataType::Hrtime | DataType::Double => 8,
        DataType::StringArray => SLOT_LEN,
        DataType::Nvlist => NVLIST_T_LEN,
        DataType::NvlistArray => SLOT_LEN + NVLIST_T_LEN,
    }
}

/// Whether a pair of the type may have `nelem` elements (`i_validate_type_nelem`, `module/nvpair/nvpair.c`).
pub(crate) fn count_ok(ty: DataType, nelem: usize) -> bool {
    match ty {
        DataType::Boolean => nelem == 0,
        DataType::BooleanArray
        | DataType::ByteArray
        | DataType::Int8Array
        | DataType::Uint8Array
        | DataType::Int16Array
        | DataType::Uint16Array
        | DataType::Int32Array
        | DataType::Uint32Array
        | DataType::Int64Array
        | DataType::Uint64Array
        | DataType::StringArray
        | DataType::NvlistArray => true,
        _ => nelem == 1,
    }
}

pub(crate) fn value_size(value: &NvValue) -> usize {
    let fixed = elem_size(value.data_type()) * value.nelem();
    match value {
        NvValue::String(s) => s.as_bytes_with_nul().len(),
        NvValue::StringArray(v) => fixed + v.as_bytes_with_nuls().len(),
        _ => fixed,
    }
}

fn pairs_size(list: &NvList, depth: usize) -> Result<usize, EncodeError> {
    let mut size = 4usize;
    for pair in list {
        let name_sz = pair.name().to_bytes_with_nul().len();
        if name_sz > MAX_NAME_LEN + 1 {
            return Err(EncodeError::TooLarge);
        }
        if pair.value().nelem() > i32::MAX as usize {
            return Err(EncodeError::TooLarge);
        }
        let own = pair_size(name_sz, value_size(pair.value()));
        if own > i32::MAX as usize {
            return Err(EncodeError::TooLarge);
        }
        size = size.checked_add(own).ok_or(EncodeError::TooLarge)?;
        for child in children(pair.value()) {
            if depth >= KERNEL_MAX_DEPTH {
                return Err(EncodeError::TooDeep);
            }
            size = size
                .checked_add(pairs_size(child, depth + 1)?)
                .ok_or(EncodeError::TooLarge)?;
        }
    }
    Ok(size)
}

pub(crate) fn children(value: &NvValue) -> &[NvList] {
    match value {
        NvValue::Nvlist(l) => std::slice::from_ref(l),
        NvValue::NvlistArray(v) => v,
        _ => &[],
    }
}

trait Sink {
    fn len(&self) -> usize;
    fn put(&mut self, bytes: &[u8]);
    /// The next `n` bytes, which the caller writes over in full.
    fn grow(&mut self, n: usize) -> &mut [u8];
    fn zero_to(&mut self, end: usize);
    fn patch(&mut self, at: usize, bytes: &[u8]);
}

impl Sink for Vec<u8> {
    fn len(&self) -> usize {
        Vec::len(self)
    }

    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }

    fn grow(&mut self, n: usize) -> &mut [u8] {
        let start = Vec::len(self);
        self.resize(start + n, 0);
        &mut self[start..]
    }

    fn zero_to(&mut self, end: usize) {
        self.resize(end, 0);
    }

    fn patch(&mut self, at: usize, bytes: &[u8]) {
        self[at..at + bytes.len()].copy_from_slice(bytes);
    }
}

struct Slice<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl Sink for Slice<'_> {
    fn len(&self) -> usize {
        self.len
    }

    fn put(&mut self, bytes: &[u8]) {
        self.grow(bytes.len()).copy_from_slice(bytes);
    }

    fn grow(&mut self, n: usize) -> &mut [u8] {
        let start = self.len;
        self.len += n;
        &mut self.buf[start..self.len]
    }

    fn zero_to(&mut self, end: usize) {
        self.buf[self.len..end].fill(0);
        self.len = end;
    }

    fn patch(&mut self, at: usize, bytes: &[u8]) {
        self.buf[at..at + bytes.len()].copy_from_slice(bytes);
    }
}

struct Writer<S> {
    buf: S,
    endian: Endian,
}

macro_rules! put {
    ($($name:ident: $t:ty),*) => {
        $(fn $name(&mut self, v: $t) {
            let bytes = match self.endian {
                Endian::Little => v.to_le_bytes(),
                Endian::Big => v.to_be_bytes(),
            };
            self.buf.put(&bytes);
        })*
    };
}

macro_rules! put_all {
    ($($name:ident: $t:ty),*) => {
        $(fn $name(&mut self, v: &[$t]) {
            let (chunks, _) = self.buf.grow(v.len() * size_of::<$t>()).as_chunks_mut::<{ size_of::<$t>() }>();
            match self.endian {
                Endian::Little => chunks.iter_mut().zip(v).for_each(|(d, x)| *d = x.to_le_bytes()),
                Endian::Big => chunks.iter_mut().zip(v).for_each(|(d, x)| *d = x.to_be_bytes()),
            }
        })*
    };
}

impl<S: Sink> Writer<S> {
    put!(u16: u16, i16: i16, i32: i32, u32: u32, i64: i64, u64: u64, f64: f64);
    put_all!(i8s: i8, i16s: i16, u16s: u16, i32s: i32, u32s: u32, i64s: i64, u64s: u64);

    fn i32_at(&mut self, at: usize, v: i32) {
        let bytes = match self.endian {
            Endian::Little => v.to_le_bytes(),
            Endian::Big => v.to_be_bytes(),
        };
        self.buf.patch(at, &bytes);
    }

    fn zero_to(&mut self, end: usize) {
        self.buf.zero_to(end);
    }
}

fn encode<S: Sink>(w: &mut Writer<S>, list: &NvList) {
    w.buf
        .put(&[NV_ENCODE_NATIVE, matches!(w.endian, Endian::Little).into(), 0, 0]);
    w.i32(NV_VERSION);
    w.u32(list.flags().bits());
    encode_pairs(w, list);
}

fn encode_pairs<S: Sink>(w: &mut Writer<S>, list: &NvList) {
    for pair in list {
        encode_pair(w, pair);
    }
    w.i32(0);
}

fn encode_pair<S: Sink>(w: &mut Writer<S>, pair: &NvPair) {
    let name = pair.name().to_bytes_with_nul();
    let value = pair.value();
    let start = w.buf.len();
    w.i32(0);
    w.i16(name.len() as i16);
    w.i16(0);
    w.i32(value.nelem() as i32);
    w.i32(value.data_type().code());
    w.buf.put(name);
    w.zero_to(start + align8(PAIR_HEADER_LEN + name.len()));
    match value {
        NvValue::Boolean => {}
        NvValue::BooleanValue(b) => w.i32((*b).into()),
        NvValue::Byte(v) | NvValue::Uint8(v) => w.buf.put(&[*v]),
        NvValue::Int8(v) => w.buf.put(&[*v as u8]),
        NvValue::Int16(v) => w.i16(*v),
        NvValue::Uint16(v) => w.u16(*v),
        NvValue::Int32(v) => w.i32(*v),
        NvValue::Uint32(v) => w.u32(*v),
        NvValue::Int64(v) | NvValue::Hrtime(v) => w.i64(*v),
        NvValue::Uint64(v) => w.u64(*v),
        NvValue::Double(v) => w.f64(*v),
        NvValue::String(s) => w.buf.put(s.as_bytes_with_nul()),
        NvValue::BooleanArray(v) => v.iter().for_each(|b| w.i32((*b).into())),
        NvValue::ByteArray(v) | NvValue::Uint8Array(v) => w.buf.put(v),
        NvValue::Int8Array(v) => w.i8s(v),
        NvValue::Int16Array(v) => w.i16s(v),
        NvValue::Uint16Array(v) => w.u16s(v),
        NvValue::Int32Array(v) => w.i32s(v),
        NvValue::Uint32Array(v) => w.u32s(v),
        NvValue::Int64Array(v) => w.i64s(v),
        NvValue::Uint64Array(v) => w.u64s(v),
        NvValue::StringArray(v) => {
            w.zero_to(w.buf.len() + SLOT_LEN * v.len());
            w.buf.put(v.as_bytes_with_nuls());
        }
        NvValue::Nvlist(l) => embedded_header(w, l),
        NvValue::NvlistArray(v) => {
            w.zero_to(w.buf.len() + SLOT_LEN * v.len());
            v.iter().for_each(|l| embedded_header(w, l));
        }
    }
    let end = start + align8(w.buf.len() - start);
    w.zero_to(end);
    w.i32_at(start, (end - start) as i32);
    for child in children(value) {
        encode_pairs(w, child);
    }
}

fn embedded_header<S: Sink>(w: &mut Writer<S>, list: &NvList) {
    w.i32(NV_VERSION);
    w.u32(list.flags().bits());
    w.buf.put(&[0; NVLIST_T_LEN - 8]);
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    endian: Endian,
    stack: Vec<NvPair>,
}

macro_rules! get {
    ($($name:ident: $t:ty),*) => {
        $(fn $name(&self, at: usize) -> $t {
            let bytes = self.buf[at..at + size_of::<$t>()].try_into().expect("caller checked the bounds");
            match self.endian {
                Endian::Little => <$t>::from_le_bytes(bytes),
                Endian::Big => <$t>::from_be_bytes(bytes),
            }
        })*
    };
}

macro_rules! get_all {
    ($($name:ident: $t:ty),*) => {
        $(fn $name(&self, at: usize, n: usize) -> Vec<$t> {
            let (chunks, _) = self.buf[at..at + n * size_of::<$t>()].as_chunks::<{ size_of::<$t>() }>();
            match self.endian {
                Endian::Little => chunks.iter().map(|c| <$t>::from_le_bytes(*c)).collect(),
                Endian::Big => chunks.iter().map(|c| <$t>::from_be_bytes(*c)).collect(),
            }
        })*
    };
}

impl Reader<'_> {
    get!(i8_at: i8, u16_at: u16, i16_at: i16, i32_at: i32, u32_at: u32, i64_at: i64, u64_at: u64, f64_at: f64);
    get_all!(i8s: i8, i16s: i16, u16s: u16, i32s: i32, u32s: u32, i64s: i64, u64s: u64);
}

enum Nested {
    None,
    One(NvFlags),
    Many { headers: usize, nelem: usize },
}

fn decode_list(r: &mut Reader<'_>, flags: NvFlags, depth: usize) -> Result<NvList, DecodeError> {
    let start = r.stack.len();
    loop {
        let offset = r.pos;
        if r.buf.len() - offset < 4 {
            return Err(DecodeError::Truncated { offset });
        }
        let size = r.i32_at(offset);
        if size == 0 {
            r.pos += 4;
            return Ok(NvList::from_stack(flags, &mut r.stack, start, depth));
        }
        let size = usize::try_from(size).map_err(|_| DecodeError::BadSize { offset })?;
        if size > r.buf.len() - offset || size < pair_size(1, 0) {
            return Err(DecodeError::BadSize { offset });
        }
        r.pos += size;
        let (name, value, nested) = decode_pair(r, offset, size)?;
        let value = match nested {
            Nested::None => value,
            Nested::One(flags) => NvValue::Nvlist(decode_child(r, flags, depth)?),
            Nested::Many { headers, nelem } => {
                let mut lists = Vec::with_capacity(nelem);
                for i in 0..nelem {
                    let flags = embedded_flags(r, headers + i * NVLIST_T_LEN)?;
                    lists.push(decode_child(r, flags, depth)?);
                }
                NvValue::NvlistArray(lists)
            }
        };
        r.stack.push(NvPair::new_unchecked(name.to_owned(), value));
    }
}

fn decode_child(r: &mut Reader<'_>, flags: NvFlags, depth: usize) -> Result<NvList, DecodeError> {
    if depth >= DECODE_MAX_DEPTH {
        return Err(DecodeError::TooDeep);
    }
    decode_list(r, flags, depth + 1)
}

fn decode_pair<'a>(r: &Reader<'a>, offset: usize, size: usize) -> Result<(&'a CStr, NvValue, Nested), DecodeError> {
    let buf = r.buf;
    let end = offset + size;
    let name_sz = usize::try_from(r.i16_at(offset + 4))
        .ok()
        .filter(|&n| n > 0 && pair_size(n, 0) <= size)
        .ok_or(DecodeError::BadName { offset })?;
    let name = CStr::from_bytes_with_nul(&buf[offset + PAIR_HEADER_LEN..offset + PAIR_HEADER_LEN + name_sz])
        .map_err(|_| DecodeError::BadName { offset })?;

    let code = r.i32_at(offset + 12);
    let ty = DataType::from_code(code).ok_or(DecodeError::UnknownType { offset, code })?;
    let nelem = usize::try_from(r.i32_at(offset + 8)).map_err(|_| DecodeError::BadCount { offset })?;
    if !count_ok(ty, nelem) {
        return Err(DecodeError::BadCount { offset });
    }

    let valoff = offset + align8(PAIR_HEADER_LEN + name_sz);
    let area = end - valoff;
    let fixed = elem_size(ty)
        .checked_mul(nelem)
        .filter(|&n| n <= area && n <= i32::MAX as usize)
        .ok_or(DecodeError::BadSize { offset })?;
    let exact = |value_sz: usize| {
        if area == align8(value_sz) {
            Ok(())
        } else {
            Err(DecodeError::BadSize { offset })
        }
    };
    let bool_of = |v: i32| match v {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(DecodeError::BadValue { offset }),
    };
    let c_str = |at: usize| CStr::from_bytes_until_nul(&buf[at..end]).map_err(|_| DecodeError::BadValue { offset });
    let mut nested = Nested::None;
    let value = match ty {
        DataType::String => {
            let s = c_str(valoff)?;
            exact(s.to_bytes_with_nul().len())?;
            NvValue::String(s.to_owned())
        }
        DataType::StringArray => {
            let strings = &buf[valoff + fixed..end];
            let mut ends = Vec::with_capacity(nelem);
            let mut next = 0;
            for _ in 0..nelem {
                let s = CStr::from_bytes_until_nul(&strings[next..]).map_err(|_| DecodeError::BadValue { offset })?;
                next += s.to_bytes_with_nul().len();
                ends.push(next);
            }
            exact(fixed + next)?;
            NvValue::StringArray(CStrings::from_parts(strings[..next].to_vec(), ends))
        }
        DataType::Nvlist => {
            exact(fixed)?;
            nested = Nested::One(embedded_flags(r, valoff)?);
            NvValue::Boolean
        }
        DataType::NvlistArray => {
            exact(fixed)?;
            nested = Nested::Many {
                headers: valoff + SLOT_LEN * nelem,
                nelem,
            };
            NvValue::Boolean
        }
        _ => {
            exact(fixed)?;
            match ty {
                DataType::Boolean => NvValue::Boolean,
                DataType::BooleanValue => NvValue::BooleanValue(bool_of(r.i32_at(valoff))?),
                DataType::Byte => NvValue::Byte(buf[valoff]),
                DataType::Int8 => NvValue::Int8(r.i8_at(valoff)),
                DataType::Uint8 => NvValue::Uint8(buf[valoff]),
                DataType::Int16 => NvValue::Int16(r.i16_at(valoff)),
                DataType::Uint16 => NvValue::Uint16(r.u16_at(valoff)),
                DataType::Int32 => NvValue::Int32(r.i32_at(valoff)),
                DataType::Uint32 => NvValue::Uint32(r.u32_at(valoff)),
                DataType::Int64 => NvValue::Int64(r.i64_at(valoff)),
                DataType::Uint64 => NvValue::Uint64(r.u64_at(valoff)),
                DataType::Hrtime => NvValue::Hrtime(r.i64_at(valoff)),
                DataType::Double => NvValue::Double(r.f64_at(valoff)),
                DataType::BooleanArray => NvValue::BooleanArray(
                    r.i32s(valoff, nelem)
                        .into_iter()
                        .map(bool_of)
                        .collect::<Result<_, _>>()?,
                ),
                DataType::ByteArray => NvValue::ByteArray(buf[valoff..valoff + nelem].to_vec()),
                DataType::Int8Array => NvValue::Int8Array(r.i8s(valoff, nelem)),
                DataType::Uint8Array => NvValue::Uint8Array(buf[valoff..valoff + nelem].to_vec()),
                DataType::Int16Array => NvValue::Int16Array(r.i16s(valoff, nelem)),
                DataType::Uint16Array => NvValue::Uint16Array(r.u16s(valoff, nelem)),
                DataType::Int32Array => NvValue::Int32Array(r.i32s(valoff, nelem)),
                DataType::Uint32Array => NvValue::Uint32Array(r.u32s(valoff, nelem)),
                DataType::Int64Array => NvValue::Int64Array(r.i64s(valoff, nelem)),
                DataType::Uint64Array => NvValue::Uint64Array(r.u64s(valoff, nelem)),
                DataType::String | DataType::StringArray | DataType::Nvlist | DataType::NvlistArray => {
                    unreachable!("matched above")
                }
            }
        }
    };
    Ok((name, value, nested))
}

fn embedded_flags(r: &Reader<'_>, at: usize) -> Result<NvFlags, DecodeError> {
    let version = r.i32_at(at);
    if version != NV_VERSION {
        return Err(DecodeError::UnsupportedVersion { offset: at, version });
    }
    Ok(NvFlags::from_bits_retain(r.u32_at(at + 4)).embedded())
}
