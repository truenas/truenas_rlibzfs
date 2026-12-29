// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::{Cursor, Read};

use truenas_zfs_ioctl::testing::{abi_decl, abi_decls, zfs_source};

use super::*;

fn substream_begin() -> Begin {
    Begin {
        header_type: SUBSTREAM,
        features: StreamFeatures::LARGE_BLOCKS | StreamFeatures::COMPRESSED | StreamFeatures::SA_SPILL,
        creation_time: 0x1122_3344_5566_7788,
        objset_type: 2,
        flags: DRR_FLAG_CLONE,
        to_guid: 0xdead_beef_0123_4567,
        from_guid: 0x0fed_cba9_8765_4321,
        to_name: "tank/fs@snap".to_owned(),
        payload_len: 0,
    }
}

fn swap(record: &Record) -> Record {
    let mut swapped = *record;
    for at in [0, PAYLOAD_LEN_AT, OBJSET_TYPE_AT, FLAGS_AT] {
        swapped[at..at + 4].reverse();
    }
    for at in [MAGIC_AT, VERSIONINFO_AT, CREATION_TIME_AT, TOGUID_AT, FROMGUID_AT] {
        swapped[at..at + 8].reverse();
    }
    swapped
}

fn words(bytes: &[u8]) -> Vec<u8> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|word| word.iter().rev().copied())
        .collect()
}

#[test]
fn fletcher4_sums_each_word_into_four_running_sums_and_skips_a_partial_word() {
    let mut bytes = Vec::new();
    for word in [1u32, 2, 0xffff_ffff] {
        bytes.extend_from_slice(&word.to_ne_bytes());
    }
    bytes.extend_from_slice(&[9, 9]);
    let a = 1 + 2 + 0xffff_ffff;
    assert_eq!(
        Fletcher4::of(&bytes).0,
        [a, 1 + 3 + a, 1 + 4 + (4 + a), 1 + 5 + (5 + (4 + a))]
    );
    let mut split = Fletcher4::default();
    split.update(&bytes[..4], false);
    split.update(&bytes[4..], false);
    assert_eq!(split, Fletcher4::of(&bytes));
    let mut swapped = Fletcher4::default();
    swapped.update(&words(&bytes[..12]), true);
    assert_eq!(swapped, Fletcher4::of(&bytes));
}

#[test]
fn a_begin_record_reads_back_in_either_byte_order_with_the_checksum_its_sender_computed() {
    let begin = substream_begin();
    let record = begin.encode().unwrap();
    let read = read_begin(&mut Cursor::new(record)).unwrap().unwrap();
    assert_eq!((read.begin.clone(), read.swapped), (begin.clone(), false));
    assert_eq!(read.checksum, Fletcher4::of(&record));
    let foreign = swap(&record);
    let read = read_begin(&mut Cursor::new(foreign)).unwrap().unwrap();
    assert_eq!((read.begin, read.swapped, read.raw), (begin, true, foreign));
    assert_eq!(read.checksum, Fletcher4::of(&words(&foreign)));
}

#[test]
fn an_end_record_in_either_byte_order_closes_a_compound_stream_where_a_begin_record_would_be() {
    let end = end_record(Some(Fletcher4([1, 2, 3, 4])));
    assert!(read_begin(&mut Cursor::new(end)).unwrap().is_none());
    let mut foreign = end;
    foreign[..4].reverse();
    assert!(read_begin(&mut Cursor::new(foreign)).unwrap().is_none());
}

#[test]
fn a_begin_record_is_refused_for_its_magic_dedup_unknown_features_header_type_or_name() {
    let refused = |begin: &Begin, edit: &dyn Fn(&mut Record)| {
        let mut record = begin.encode().unwrap();
        edit(&mut record);
        match read_begin(&mut Cursor::new(record)) {
            Err(ReplicationError::BadStream(e)) => e,
            other => panic!("{other:?}"),
        }
    };
    let begin = substream_begin();
    assert_eq!(refused(&begin, &|r| r[MAGIC_AT] ^= 1), StreamError::BadMagic);
    assert_eq!(refused(&begin, &|r| put_u32(r, 0, OBJECT)), StreamError::BadMagic);
    let with = |features| Begin {
        features,
        ..substream_begin()
    };
    assert_eq!(
        refused(&with(StreamFeatures::DEDUP), &|_| {}),
        StreamError::Deduplicated
    );
    assert_eq!(
        refused(&with(StreamFeatures::from_bits_retain(1 << 18 | 1 << 2)), &|_| {}),
        StreamError::UnsupportedFeatures(1 << 18)
    );
    let kind = Begin {
        header_type: 3,
        ..substream_begin()
    };
    assert_eq!(refused(&kind, &|_| {}), StreamError::BadHeaderType(3));
    let unnamed = Begin {
        to_name: "tank/fs".to_owned(),
        ..substream_begin()
    };
    assert_eq!(refused(&unnamed, &|_| {}), StreamError::BadSnapshotName);
    assert_eq!(
        refused(&begin, &|r| r[TONAME_AT..].fill(b'a')),
        StreamError::BadSnapshotName
    );
    let short = &begin.encode().unwrap()[..REPLAY_RECORD_LEN - 1];
    assert!(matches!(
        read_begin(&mut Cursor::new(short)),
        Err(ReplicationError::BadStream(StreamError::Truncated))
    ));
}

#[test]
fn a_begin_record_holds_a_name_of_255_bytes_with_its_nul_and_none_with_a_nul_of_its_own() {
    let named = |to_name: String| Begin {
        to_name,
        ..substream_begin()
    };
    let longest = format!("tank@{}", "s".repeat(250));
    let record = named(longest.clone()).encode().unwrap();
    assert_eq!(
        read_begin(&mut Cursor::new(record)).unwrap().unwrap().begin.to_name,
        longest
    );
    assert_eq!(named(format!("{longest}s")).encode(), None);
    assert_eq!(named("tank@a\0b".to_owned()).encode(), None);
}

#[test]
fn a_compound_header_ends_with_the_checksum_of_its_begin_record_and_list_and_no_other_end_is_taken() {
    let payload = [7u8; 20];
    let begin = Begin::compound("tank/fs@snap".to_owned(), StreamFeatures::empty(), 20)
        .encode()
        .unwrap();
    let mut out = Vec::new();
    write_compound_header(&mut out, &begin, &payload).unwrap();
    assert_eq!(out.len(), 2 * REPLAY_RECORD_LEN + 20);
    let mut input = Cursor::new(&out);
    let read = read_begin(&mut input).unwrap().unwrap();
    assert_eq!((read.begin.header_type, read.begin.payload_len), (COMPOUNDSTREAM, 20));
    let mut sum = read.checksum;
    let mut list = [0; 20];
    input.read_exact(&mut list).unwrap();
    sum.update(&list, false);
    read_header_end(&mut input, false, sum).unwrap();
    let mut input = Cursor::new([&out[..REPLAY_RECORD_LEN + 20], &begin[..]].concat());
    read_begin(&mut input).unwrap();
    input.set_position((REPLAY_RECORD_LEN + 20) as u64);
    assert!(matches!(
        read_header_end(&mut input, false, sum),
        Err(ReplicationError::BadStream(StreamError::NoHeaderEnd))
    ));
    let mut other = sum;
    other.0[3] ^= 1;
    let mut input = Cursor::new(&out[REPLAY_RECORD_LEN + 20..]);
    assert!(matches!(
        read_header_end(&mut input, false, other),
        Err(ReplicationError::BadStream(StreamError::HeaderChecksum))
    ));
}

#[test]
fn the_fields_this_crate_reads_sit_where_the_replay_record_of_the_zfs_tree_puts_them() {
    let Some(abi) = zfs_source("lib/libzfs_core/libzfs_core.abi") else {
        return;
    };
    let decls = abi_decls(&abi);
    let offset = |decl: &str, member: &str| {
        let decl = abi_decl(&decls, &format!("<class-decl name='{decl}' "));
        let (_, bits) = decl
            .members
            .iter()
            .find(|(name, _)| name == member)
            .unwrap_or_else(|| panic!("no {member}"));
        bits.unwrap() / 8
    };
    let union = offset("dmu_replay_record", "drr_u");
    assert_eq!(offset("dmu_replay_record", "drr_payloadlen"), PAYLOAD_LEN_AT);
    for (member, at) in [
        ("drr_magic", MAGIC_AT),
        ("drr_versioninfo", VERSIONINFO_AT),
        ("drr_creation_time", CREATION_TIME_AT),
        ("drr_type", OBJSET_TYPE_AT),
        ("drr_flags", FLAGS_AT),
        ("drr_toguid", TOGUID_AT),
        ("drr_fromguid", FROMGUID_AT),
        ("drr_toname", TONAME_AT),
    ] {
        assert_eq!(union + offset("drr_begin", member), at, "{member}");
    }
    for (decl, member, at) in [
        ("drr_end", "drr_checksum", END_CHECKSUM_AT),
        ("drr_object", "drr_bonuslen", OBJECT_BONUSLEN_AT),
        ("drr_object", "drr_raw_bonuslen", OBJECT_RAW_BONUSLEN_AT),
        ("drr_write", "drr_logical_size", WRITE_LOGICAL_SIZE_AT),
        ("drr_write", "drr_compressiontype", WRITE_COMPRESSIONTYPE_AT),
        ("drr_write", "drr_compressed_size", WRITE_COMPRESSED_SIZE_AT),
        ("drr_spill", "drr_length", SPILL_LENGTH_AT),
        ("drr_spill", "drr_compressed_size", SPILL_COMPRESSED_SIZE_AT),
        ("drr_write_embedded", "drr_psize", WRITE_EMBEDDED_PSIZE_AT),
    ] {
        assert_eq!(union + offset(decl, member), at, "{decl}.{member}");
    }
    let header = zfs_source("include/sys/zfs_ioctl.h").unwrap();
    let body = header
        .split("DRR_BEGIN, DRR_OBJECT, ")
        .nth(1)
        .unwrap()
        .split("DRR_NUMTYPES")
        .next()
        .unwrap();
    let names: Vec<&str> = ["DRR_BEGIN", "DRR_OBJECT"]
        .into_iter()
        .chain(body.split(',').map(str::trim).filter(|name| !name.is_empty()))
        .collect();
    let ours = [
        ("DRR_BEGIN", BEGIN),
        ("DRR_OBJECT", OBJECT),
        ("DRR_FREEOBJECTS", FREEOBJECTS),
        ("DRR_WRITE", WRITE),
        ("DRR_FREE", FREE),
        ("DRR_END", END),
        ("DRR_WRITE_BYREF", WRITE_BYREF),
        ("DRR_SPILL", SPILL),
        ("DRR_WRITE_EMBEDDED", WRITE_EMBEDDED),
        ("DRR_OBJECT_RANGE", OBJECT_RANGE),
        ("DRR_REDACT", REDACT),
    ];
    assert_eq!(names, ours.iter().map(|(name, _)| *name).collect::<Vec<_>>());
    for (i, (_, value)) in ours.iter().enumerate() {
        assert_eq!(*value as usize, i);
    }
}

#[test]
fn the_features_a_receive_takes_are_the_mask_of_the_zfs_tree() {
    let Some(header) = zfs_source("include/sys/zfs_ioctl.h") else {
        return;
    };
    let bit = |name: &str| {
        let define = format!("#define\tDMU_BACKUP_FEATURE_{name}");
        let line = header
            .lines()
            .find(|line| {
                line.strip_prefix(&define)
                    .is_some_and(|rest| rest.starts_with([' ', '\t']))
            })
            .unwrap_or_else(|| panic!("no {name}"));
        let shift = line.split("<<").nth(1).unwrap().trim().trim_end_matches(')');
        1u64 << shift.parse::<u32>().unwrap()
    };
    for (name, flag) in StreamFeatures::all().iter_names() {
        assert_eq!(bit(name), flag.bits(), "{name}");
    }
    let mask = header
        .split("#define\tDMU_BACKUP_FEATURE_MASK")
        .nth(1)
        .unwrap()
        .split("\n\n")
        .next()
        .unwrap();
    let mut masked = StreamFeatures::empty();
    for name in mask
        .split(['|', '(', ')', '\\', ' ', '\t', '\n'])
        .filter_map(|word| word.strip_prefix("DMU_BACKUP_FEATURE_"))
    {
        masked |= StreamFeatures::from_name(name).unwrap_or_else(|| panic!("{name}"));
    }
    assert_eq!(masked, StreamFeatures::RECEIVABLE);
}

fn record(kind: u32, fields: &[(usize, &[u8])]) -> Record {
    let mut record = [0; REPLAY_RECORD_LEN];
    put_u32(&mut record, 0, kind);
    for (at, bytes) in fields {
        record[*at..*at + bytes.len()].copy_from_slice(bytes);
    }
    record
}

#[test]
fn a_skipped_stream_is_read_to_its_end_record_past_each_payload_its_record_type_announces() {
    let mut stream = Vec::new();
    let mut add = |record: Record, payload: usize| {
        stream.extend_from_slice(&record);
        stream.extend(std::iter::repeat_n(0xee, payload));
    };
    add(record(BEGIN, &[(PAYLOAD_LEN_AT, &12u32.to_ne_bytes())]), 12);
    add(record(OBJECT, &[(OBJECT_BONUSLEN_AT, &13u32.to_ne_bytes())]), 16);
    add(
        record(
            OBJECT,
            &[
                (OBJECT_BONUSLEN_AT, &13u32.to_ne_bytes()),
                (OBJECT_RAW_BONUSLEN_AT, &20u32.to_ne_bytes()),
            ],
        ),
        20,
    );
    add(record(WRITE, &[(WRITE_LOGICAL_SIZE_AT, &4096u64.to_ne_bytes())]), 4096);
    add(
        record(
            WRITE,
            &[
                (WRITE_LOGICAL_SIZE_AT, &4096u64.to_ne_bytes()),
                (WRITE_COMPRESSIONTYPE_AT, &[15]),
                (WRITE_COMPRESSED_SIZE_AT, &512u64.to_ne_bytes()),
            ],
        ),
        512,
    );
    add(record(SPILL, &[(SPILL_LENGTH_AT, &64u64.to_ne_bytes())]), 64);
    add(
        record(
            SPILL,
            &[
                (SPILL_LENGTH_AT, &64u64.to_ne_bytes()),
                (SPILL_COMPRESSED_SIZE_AT, &24u64.to_ne_bytes()),
            ],
        ),
        24,
    );
    add(
        record(WRITE_EMBEDDED, &[(WRITE_EMBEDDED_PSIZE_AT, &17u32.to_ne_bytes())]),
        24,
    );
    for kind in [FREEOBJECTS, FREE, WRITE_BYREF, OBJECT_RANGE, REDACT] {
        add(record(kind, &[(8, &[0xff; 32])]), 0);
    }
    add(end_record(None), 0);
    stream.extend_from_slice(b"next");
    let mut input = Cursor::new(&stream);
    skip_stream(&mut input, false).unwrap();
    assert_eq!(&stream[usize::try_from(input.position()).unwrap()..], b"next");
}

#[test]
fn a_skipped_stream_of_the_other_byte_order_reads_its_lengths_swapped() {
    let mut write = record(WRITE, &[]);
    put_u32(&mut write, 0, WRITE.swap_bytes());
    put_u64(&mut write, WRITE_LOGICAL_SIZE_AT, 8u64.swap_bytes());
    let mut end = end_record(None);
    end[..4].reverse();
    let mut stream = write.to_vec();
    stream.extend_from_slice(&[1; 8]);
    stream.extend_from_slice(&end);
    let mut input = Cursor::new(&stream);
    skip_stream(&mut input, true).unwrap();
    assert_eq!(input.position(), stream.len() as u64);
}

#[test]
fn a_skipped_stream_that_ends_early_or_holds_an_unknown_record_fails() {
    let mut stream = record(WRITE, &[(WRITE_LOGICAL_SIZE_AT, &100u64.to_ne_bytes())]).to_vec();
    stream.extend_from_slice(&[0; 99]);
    assert!(matches!(
        skip_stream(&mut Cursor::new(&stream), false),
        Err(ReplicationError::BadStream(StreamError::Truncated))
    ));
    let unknown = record(11, &[]);
    assert!(matches!(
        skip_stream(&mut Cursor::new(unknown), false),
        Err(ReplicationError::BadStream(StreamError::BadRecordType(11)))
    ));
}
