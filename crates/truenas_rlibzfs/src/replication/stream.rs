// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::{self, Read, Write};

use truenas_zfs_ioctl::REPLAY_RECORD_LEN;

use super::error::{ReplicationError, StreamError};

pub(crate) const BACKUP_MAGIC: u64 = 0x2_f5ba_cbac;

pub(crate) const BEGIN: u32 = 0;
pub(crate) const OBJECT: u32 = 1;
pub(crate) const FREEOBJECTS: u32 = 2;
pub(crate) const WRITE: u32 = 3;
pub(crate) const FREE: u32 = 4;
pub(crate) const END: u32 = 5;
pub(crate) const WRITE_BYREF: u32 = 6;
pub(crate) const SPILL: u32 = 7;
pub(crate) const WRITE_EMBEDDED: u32 = 8;
pub(crate) const OBJECT_RANGE: u32 = 9;
pub(crate) const REDACT: u32 = 10;

pub(crate) const SUBSTREAM: u64 = 1;
pub(crate) const COMPOUNDSTREAM: u64 = 2;

pub(crate) const DRR_FLAG_CLONE: u32 = 1 << 0;

const PAYLOAD_LEN_AT: usize = 4;
const MAGIC_AT: usize = 8;
const VERSIONINFO_AT: usize = 16;
const CREATION_TIME_AT: usize = 24;
const OBJSET_TYPE_AT: usize = 32;
const FLAGS_AT: usize = 36;
const TOGUID_AT: usize = 40;
const FROMGUID_AT: usize = 48;
const TONAME_AT: usize = 56;
const END_CHECKSUM_AT: usize = 8;
const OBJECT_BONUSLEN_AT: usize = 28;
const OBJECT_RAW_BONUSLEN_AT: usize = 36;
const WRITE_LOGICAL_SIZE_AT: usize = 32;
const WRITE_COMPRESSIONTYPE_AT: usize = 50;
const WRITE_COMPRESSED_SIZE_AT: usize = 96;
const SPILL_LENGTH_AT: usize = 16;
const SPILL_COMPRESSED_SIZE_AT: usize = 40;
const WRITE_EMBEDDED_PSIZE_AT: usize = 52;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub(crate) struct StreamFeatures: u64 {
        const DEDUP = 1 << 0;
        const DEDUPPROPS = 1 << 1;
        const SA_SPILL = 1 << 2;
        const EMBED_DATA = 1 << 16;
        const LZ4 = 1 << 17;
        const LARGE_BLOCKS = 1 << 19;
        const RESUMING = 1 << 20;
        const REDACTED = 1 << 21;
        const COMPRESSED = 1 << 22;
        const LARGE_DNODE = 1 << 23;
        const RAW = 1 << 24;
        const ZSTD = 1 << 25;
        const HOLDS = 1 << 26;
        const SWITCH_TO_LARGE_BLOCKS = 1 << 27;
        const LONGNAME = 1 << 28;
        const LARGE_MICROZAP = 1 << 29;
    }
}

impl StreamFeatures {
    /// The features libzfs receives (`DMU_BACKUP_FEATURE_MASK`).
    pub(crate) const RECEIVABLE: Self = Self::all().difference(Self::DEDUP.union(Self::DEDUPPROPS));
}

/// The fletcher-4 checksum of a stream's records (`fletcher_4_incremental_native` and
/// `fletcher_4_incremental_byteswap`, `module/zcommon/zfs_fletcher.c`). Bytes past the last whole word are left out,
/// as those functions leave them out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fletcher4(pub(crate) [u64; 4]);

impl Fletcher4 {
    pub(crate) fn update(&mut self, bytes: &[u8], swapped: bool) {
        let [mut a, mut b, mut c, mut d] = self.0;
        for word in bytes.as_chunks::<4>().0 {
            let word = u32::from_ne_bytes(*word);
            let word = if swapped { word.swap_bytes() } else { word };
            a = a.wrapping_add(u64::from(word));
            b = b.wrapping_add(a);
            c = c.wrapping_add(b);
            d = d.wrapping_add(c);
        }
        self.0 = [a, b, c, d];
    }

    pub(crate) fn of(bytes: &[u8]) -> Self {
        let mut sum = Self::default();
        sum.update(bytes, false);
        sum
    }
}

pub(crate) type Record = [u8; REPLAY_RECORD_LEN];

fn u32_at(record: &[u8], at: usize, swapped: bool) -> u32 {
    let n = u32::from_ne_bytes(record[at..at + 4].try_into().expect("four bytes"));
    if swapped { n.swap_bytes() } else { n }
}

fn u64_at(record: &[u8], at: usize, swapped: bool) -> u64 {
    let n = u64::from_ne_bytes(record[at..at + 8].try_into().expect("eight bytes"));
    if swapped { n.swap_bytes() } else { n }
}

fn put_u32(record: &mut Record, at: usize, n: u32) {
    record[at..at + 4].copy_from_slice(&n.to_ne_bytes());
}

fn put_u64(record: &mut Record, at: usize, n: u64) {
    record[at..at + 8].copy_from_slice(&n.to_ne_bytes());
}

/// The fields of a begin record (`struct drr_begin`, `include/sys/zfs_ioctl.h`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Begin {
    pub(crate) header_type: u64,
    pub(crate) features: StreamFeatures,
    pub(crate) creation_time: u64,
    pub(crate) objset_type: u32,
    pub(crate) flags: u32,
    pub(crate) to_guid: u64,
    pub(crate) from_guid: u64,
    pub(crate) to_name: String,
    pub(crate) payload_len: u32,
}

impl Begin {
    /// The begin record of a compound stream, which `send_prelim_records` writes (`lib/libzfs/libzfs_sendrecv.c`).
    pub(crate) fn compound(to_name: String, features: StreamFeatures, payload_len: u32) -> Self {
        Self {
            header_type: COMPOUNDSTREAM,
            features,
            creation_time: 0,
            objset_type: 0,
            flags: 0,
            to_guid: 0,
            from_guid: 0,
            to_name,
            payload_len,
        }
    }

    pub(crate) fn encode(&self) -> Option<Record> {
        let name = self.to_name.as_bytes();
        if name.len() >= REPLAY_RECORD_LEN - TONAME_AT || name.contains(&0) {
            return None;
        }
        let mut record = [0; REPLAY_RECORD_LEN];
        put_u32(&mut record, 0, BEGIN);
        put_u32(&mut record, PAYLOAD_LEN_AT, self.payload_len);
        put_u64(&mut record, MAGIC_AT, BACKUP_MAGIC);
        put_u64(
            &mut record,
            VERSIONINFO_AT,
            (self.header_type & 3) | ((self.features.bits() & ((1 << 56) - 1)) << 2),
        );
        put_u64(&mut record, CREATION_TIME_AT, self.creation_time);
        put_u32(&mut record, OBJSET_TYPE_AT, self.objset_type);
        put_u32(&mut record, FLAGS_AT, self.flags);
        put_u64(&mut record, TOGUID_AT, self.to_guid);
        put_u64(&mut record, FROMGUID_AT, self.from_guid);
        record[TONAME_AT..TONAME_AT + name.len()].copy_from_slice(name);
        Some(record)
    }

    pub(crate) fn to_fs(&self) -> &str {
        self.to_name.split_once('@').map_or(&self.to_name, |(fs, _)| fs)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ReadBegin {
    pub(crate) raw: Record,
    pub(crate) begin: Begin,
    pub(crate) swapped: bool,
    pub(crate) checksum: Fletcher4,
}

pub(crate) fn read_full(input: &mut impl Read, buf: &mut [u8]) -> Result<(), ReplicationError> {
    input.read_exact(buf).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => ReplicationError::BadStream(StreamError::Truncated),
        _ => ReplicationError::Io(e),
    })
}

/// Reads the next stream's begin record and checks it as `zfs_receive_impl` does (`lib/libzfs/libzfs_sendrecv.c`).
pub(crate) fn read_begin(input: &mut impl Read) -> Result<Option<ReadBegin>, ReplicationError> {
    let mut raw = [0; REPLAY_RECORD_LEN];
    read_full(input, &mut raw)?;
    let record_type = u32_at(&raw, 0, false);
    if record_type == END || record_type.swap_bytes() == END {
        return Ok(None);
    }
    let swapped = match u64_at(&raw, MAGIC_AT, false) {
        BACKUP_MAGIC => false,
        magic if magic.swap_bytes() == BACKUP_MAGIC => true,
        _ => return Err(StreamError::BadMagic.into()),
    };
    if u32_at(&raw, 0, swapped) != BEGIN {
        return Err(StreamError::BadMagic.into());
    }
    let versioninfo = u64_at(&raw, VERSIONINFO_AT, swapped);
    let header_type = versioninfo & 3;
    let features = StreamFeatures::from_bits_retain((versioninfo >> 2) & ((1 << 56) - 1));
    if features.contains(StreamFeatures::DEDUP) {
        return Err(StreamError::Deduplicated.into());
    }
    if !StreamFeatures::RECEIVABLE.contains(features) {
        return Err(StreamError::UnsupportedFeatures(features.difference(StreamFeatures::RECEIVABLE).bits()).into());
    }
    if !matches!(header_type, SUBSTREAM | COMPOUNDSTREAM) {
        return Err(StreamError::BadHeaderType(header_type).into());
    }
    let name = &raw[TONAME_AT..];
    let to_name = name
        .iter()
        .position(|&b| b == 0)
        .and_then(|end| std::str::from_utf8(&name[..end]).ok())
        .filter(|name| name.contains('@'))
        .ok_or(StreamError::BadSnapshotName)?
        .to_owned();
    let mut checksum = Fletcher4::default();
    checksum.update(&raw, swapped);
    Ok(Some(ReadBegin {
        begin: Begin {
            header_type,
            features,
            creation_time: u64_at(&raw, CREATION_TIME_AT, swapped),
            objset_type: u32_at(&raw, OBJSET_TYPE_AT, swapped),
            flags: u32_at(&raw, FLAGS_AT, swapped),
            to_guid: u64_at(&raw, TOGUID_AT, swapped),
            from_guid: u64_at(&raw, FROMGUID_AT, swapped),
            to_name,
            payload_len: u32_at(&raw, PAYLOAD_LEN_AT, swapped),
        },
        raw,
        swapped,
        checksum,
    }))
}

/// An end record carrying `checksum`, or none, which closes a compound stream (`send_conclusion_record`).
pub(crate) fn end_record(checksum: Option<Fletcher4>) -> Record {
    let mut record = [0; REPLAY_RECORD_LEN];
    put_u32(&mut record, 0, END);
    for (i, word) in checksum.unwrap_or_default().0.into_iter().enumerate() {
        put_u64(&mut record, END_CHECKSUM_AT + 8 * i, word);
    }
    record
}

/// Writes the records that open a compound stream (`send_prelim_records`).
pub(crate) fn write_compound_header(out: &mut impl Write, begin: &Record, payload: &[u8]) -> io::Result<()> {
    let mut checksum = Fletcher4::default();
    checksum.update(begin, false);
    checksum.update(payload, false);
    let mut records = Vec::with_capacity(2 * REPLAY_RECORD_LEN + payload.len());
    records.extend_from_slice(begin);
    records.extend_from_slice(payload);
    records.extend_from_slice(&end_record(Some(checksum)));
    out.write_all(&records)
}

pub(crate) fn end_checksum(record: &Record, swapped: bool) -> Option<Fletcher4> {
    (u32_at(record, 0, swapped) == END).then(|| {
        Fletcher4(std::array::from_fn(|i| {
            u64_at(record, END_CHECKSUM_AT + 8 * i, swapped)
        }))
    })
}

pub(crate) fn read_header_end(
    input: &mut impl Read,
    swapped: bool,
    checksum: Fletcher4,
) -> Result<(), ReplicationError> {
    let mut record = [0; REPLAY_RECORD_LEN];
    read_full(input, &mut record)?;
    match end_checksum(&record, swapped) {
        None => Err(StreamError::NoHeaderEnd.into()),
        Some(end) if end != checksum => Err(StreamError::HeaderChecksum.into()),
        Some(_) => Ok(()),
    }
}

/// The length of the payload that follows a record (`recv_skip`).
pub(crate) fn payload_len(record: &Record, swapped: bool) -> Result<Option<u64>, StreamError> {
    let round8 = |n: u32| (u64::from(n) + 7) & !7;
    Ok(Some(match u32_at(record, 0, swapped) {
        BEGIN => u64::from(u32_at(record, PAYLOAD_LEN_AT, swapped)),
        END => return Ok(None),
        OBJECT => match u32_at(record, OBJECT_RAW_BONUSLEN_AT, swapped) {
            0 => round8(u32_at(record, OBJECT_BONUSLEN_AT, swapped)),
            raw => u64::from(raw),
        },
        WRITE => match record[WRITE_COMPRESSIONTYPE_AT] {
            0 => u64_at(record, WRITE_LOGICAL_SIZE_AT, swapped),
            _ => u64_at(record, WRITE_COMPRESSED_SIZE_AT, swapped),
        },
        SPILL => match u64_at(record, SPILL_COMPRESSED_SIZE_AT, swapped) {
            0 => u64_at(record, SPILL_LENGTH_AT, swapped),
            compressed => compressed,
        },
        WRITE_EMBEDDED => round8(u32_at(record, WRITE_EMBEDDED_PSIZE_AT, swapped)),
        FREEOBJECTS | FREE | WRITE_BYREF | OBJECT_RANGE | REDACT => 0,
        other => return Err(StreamError::BadRecordType(other)),
    }))
}

pub(crate) fn skip_stream(input: &mut impl Read, swapped: bool) -> Result<(), ReplicationError> {
    let mut record = [0; REPLAY_RECORD_LEN];
    loop {
        read_full(input, &mut record)?;
        let Some(len) = payload_len(&record, swapped)? else {
            return Ok(());
        };
        discard(input, len)?;
    }
}

pub(crate) fn discard(input: &mut impl Read, len: u64) -> Result<(), ReplicationError> {
    let copied = io::copy(&mut Read::take(&mut *input, len), &mut io::sink()).map_err(ReplicationError::Io)?;
    if copied != len {
        return Err(StreamError::Truncated.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
