// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::{self, Read};
use std::os::fd::AsFd;

use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;
use crate::replication::inflate::adler32;
use crate::snapshot::model::{Model, kernel, reason, state};

fn stored(data: &[u8]) -> Vec<u8> {
    let mut stream = vec![0x78, 0x01];
    let mut chunks: Vec<&[u8]> = data.chunks(0xffff).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let last = chunks.len() - 1;
    for (i, chunk) in chunks.into_iter().enumerate() {
        stream.push(u8::from(i == last));
        let len = chunk.len() as u16;
        stream.extend_from_slice(&len.to_le_bytes());
        stream.extend_from_slice(&(!len).to_le_bytes());
        stream.extend_from_slice(chunk);
    }
    stream.extend_from_slice(&adler32(data).to_be_bytes());
    stream
}

fn token_of_payload(compressed: &[u8], packed_len: usize) -> String {
    let payload: String = compressed.iter().map(|b| format!("{b:02x}")).collect();
    format!("1-{:x}-{packed_len:x}-{payload}", Fletcher4::of(compressed).0[0])
}

pub(crate) fn token_of(list: &NvList) -> String {
    let packed = list.pack_native().unwrap();
    token_of_payload(&stored(&packed), packed.len())
}

pub(crate) fn fields(to_name: &str, to_guid: u64) -> NvList {
    let mut list = NvList::new();
    list.push("object", 5u64).unwrap();
    list.push("offset", 0x2_0000u64).unwrap();
    list.push("bytes", 1_234_567u64).unwrap();
    list.push("toguid", to_guid).unwrap();
    list.push_string("toname", to_name).unwrap();
    list
}

#[test]
fn a_token_gives_what_its_list_holds() {
    let mut list = fields("pool/fs@s2", 0x5);
    list.push("fromguid", 0x4u64).unwrap();
    for flag in ["largeblockok", "embedok", "compressok", "rawok", "savedok"] {
        list.push(flag, NvValue::Boolean).unwrap();
    }
    list.push("redact_snaps", vec![1u64, 2]).unwrap();
    list.push("book_redact_snaps", vec![3u64]).unwrap();
    assert_eq!(
        ResumeToken::decode(&token_of(&list)).unwrap(),
        ResumeToken {
            to_name: "pool/fs@s2".to_owned(),
            to_guid: 0x5,
            from_guid: Some(0x4),
            object: 5,
            offset: 0x2_0000,
            bytes: 1_234_567,
            large_blocks: true,
            embed_data: true,
            compressed: true,
            raw: true,
            saved: true,
            redact_snaps: Some(vec![1, 2]),
            book_redact_snaps: Some(vec![3]),
        }
    );
    let plain = ResumeToken::decode(&token_of(&fields("pool/fs@s2", 0x5))).unwrap();
    assert_eq!(
        (plain.from_guid, plain.large_blocks, plain.raw, plain.redact_snaps),
        (None, false, false, None)
    );
}

const KERNEL: &str = "1-de45b435d-100-789c636064000310a501c49c50360710a715e5e7a69766a63040c1ec5b536aed24ae9a2900d9ec48e\
                      af293b252934b181898a1ea30e4d3d28a534b18a03c883c1b927c5265496a31901610e0c2aabf241fe28a45a68d76673e\
                      8abf324092e704cbe725e6a63230149516a71655a515eb1795e81717253b141b41dc2301b719a22735372935253f1bcc0\
                      7006f39232c";

#[test]
fn a_token_the_kernel_wrote_is_read_as_zfs_send_nvt_reads_it() {
    assert_eq!(
        ResumeToken::decode(KERNEL).unwrap(),
        ResumeToken {
            to_name: "ruserzfs/rt/src@s2".to_owned(),
            to_guid: 0xea17_f1cc_3e81_35a2,
            from_guid: Some(0x36d5_183e_7d94_da9b),
            object: 3,
            offset: 0x8_0000,
            bytes: 0xa_1010,
            embed_data: true,
            ..ResumeToken::default()
        }
    );
}

#[test]
fn a_token_is_refused_for_each_way_zfs_send_t_finds_one_corrupt() {
    let good = token_of(&fields("pool/fs@s", 1));
    let parts: Vec<&str> = good.splitn(4, '-').collect();
    let with = |i: usize, part: &str| {
        let mut parts = parts.clone();
        parts[i] = part;
        parts.join("-")
    };
    let decode = |token: &str| ResumeToken::decode(token).err();
    let format = [
        "",
        "1",
        "1-2-3",
        "x-0-0-00",
        "+1-0-0-00",
        "1-g-0-00",
        "1-+0-0-00",
        "1--0-00",
        "-1-0-00",
        "1-0-00000000000000000-00",
    ];
    for token in format {
        assert_eq!(decode(token), Some(TokenError::Format), "{token:?}");
    }
    assert_eq!(decode(&with(0, "2")), Some(TokenError::Version(2)));
    let payload = parts[3];
    assert_eq!(decode(&with(3, &payload[1..])), Some(TokenError::NotHex));
    assert_eq!(
        decode(&with(3, &format!("{}g", &payload[1..]))),
        Some(TokenError::NotHex)
    );
    assert_eq!(decode(&with(1, "1")), Some(TokenError::Checksum));
    let len = usize::from_str_radix(parts[2], 16).unwrap();
    for wrong in [len - 1, len + 1, (1 << 20) + 1] {
        assert_eq!(decode(&with(2, &format!("{wrong:x}"))), Some(TokenError::Decompression));
    }
    let bomb = vec![0; (1 << 20) + 1];
    assert_eq!(
        decode(&token_of_payload(&stored(&bomb), bomb.len())),
        Some(TokenError::Decompression)
    );
    assert_eq!(
        decode(&token_of_payload(b"\x00\xff\x00\xff", 4)),
        Some(TokenError::Decompression)
    );
    assert_eq!(
        decode(&token_of_payload(&stored(b"nvlist?"), 7)),
        Some(TokenError::Unpack)
    );
    for field in ["toname", "object", "offset", "bytes", "toguid"] {
        let mut list = fields("pool/fs@s", 1);
        list.remove(field);
        assert_eq!(decode(&token_of(&list)), Some(TokenError::Missing(field)));
        list.push_string(field, "1").unwrap();
        if field == "toname" {
            list.remove(field);
            list.push(field, 1u64).unwrap();
        }
        assert_eq!(decode(&token_of(&list)), Some(TokenError::Missing(field)));
    }
}

#[test]
fn a_fromguid_of_zero_or_of_another_type_leaves_the_stream_full_and_a_flag_of_any_type_counts() {
    for fromguid in [NvValue::Uint64(0), NvValue::Uint32(7)] {
        let mut list = fields("pool/fs@s", 1);
        list.push("fromguid", fromguid).unwrap();
        list.push("largeblockok", 0u64).unwrap();
        list.push("redact_snaps", 1u64).unwrap();
        let token = ResumeToken::decode(&token_of(&list)).unwrap();
        assert_eq!(
            (token.from_guid, token.large_blocks, token.redact_snaps),
            (None, true, None)
        );
    }
}

const A: u64 = 0xa;
const S: u64 = 0x5;

fn model(resources: &[(&str, u64)], guids: &[(&str, u64)], bookmarks: &[&str]) -> Model {
    let volumes: Vec<&str> = resources
        .iter()
        .map(|&(name, _)| name)
        .filter(|name| name.ends_with("/vol"))
        .collect();
    let mut model = Model::new(resources, &volumes);
    for &(name, guid) in guids {
        model.guids.insert(name.to_owned(), guid);
    }
    for &bookmark in bookmarks {
        model.bookmarks.insert(bookmark.to_owned(), 1);
    }
    model
}

#[derive(Clone, Copy, Default)]
struct Asked<'p> {
    embed_data: bool,
    progress: Option<&'p SendProgress>,
}

fn resume(model: Model, token: &str, asked: Asked<'_>) -> Result<Model, Error> {
    let (zfs, shared) = kernel(model);
    let (mut reader, writer) = io::pipe().unwrap();
    let result = zfs.resume_send(&ResumeSendArgs {
        stream: ResumeStream {
            token,
            embed_data: asked.embed_data,
            ..ResumeStream::default()
        },
        output: writer.as_fd(),
        progress: asked.progress,
    });
    drop(writer);
    reader.read_to_end(&mut Vec::new()).unwrap();
    result.map(|()| std::mem::take(&mut *state(&shared)))
}

fn sent(model: &Model, ioc: Ioc) -> Option<(String, NvList)> {
    model
        .sent
        .iter()
        .find(|(sent, ..)| *sent == ioc)
        .map(|(_, name, list)| (name.clone(), list.clone()))
}

fn flags(list: &NvList) -> Vec<&'static str> {
    ["largeblockok", "embedok", "compressok", "rawok", "savedok"]
        .into_iter()
        .filter(|flag| list.contains(flag))
        .collect()
}

#[test]
fn a_resume_sends_the_snapshot_with_the_tokens_guid_from_where_it_broke_off_with_its_flags_and_those_asked() {
    let renamed = || model(&[("pool/fs", 1), ("pool/fs@new", 2)], &[("pool/fs@new", S)], &[]);
    let mut list = fields("pool/fs@old", S);
    list.push("largeblockok", NvValue::Boolean).unwrap();
    list.push("compressok", NvValue::Boolean).unwrap();
    let token = token_of(&list);
    let asked = Asked {
        embed_data: true,
        ..Asked::default()
    };
    let model = resume(renamed(), &token, asked).unwrap();
    let (snapshot, list) = sent(&model, Ioc::SendNew).unwrap();
    assert_eq!(snapshot, "pool/fs@new");
    assert_eq!(flags(&list), ["largeblockok", "embedok", "compressok"]);
    assert_eq!(
        (
            list.lookup::<u64>("resume_object").unwrap(),
            list.lookup::<u64>("resume_offset").unwrap(),
            list.contains("fromsnap")
        ),
        (5, 0x2_0000, false)
    );
}

#[test]
fn each_flag_of_the_token_and_each_one_asked_is_a_flag_of_the_resumed_send_and_raw_asks_for_the_others_too() {
    let plain = fields("pool/fs@s", S);
    let decoded = |list: &NvList| ResumeToken::decode(&token_of(list)).unwrap();
    for (field, flag) in [
        ("largeblockok", SendFlags::LARGE_BLOCK),
        ("embedok", SendFlags::EMBED_DATA),
        ("compressok", SendFlags::COMPRESS),
        ("rawok", SendFlags::RAW),
        ("savedok", SendFlags::SAVED),
    ] {
        let mut list = plain.clone();
        list.push(field, NvValue::Boolean).unwrap();
        assert_eq!(ResumeStream::default().flags(&decoded(&list)), flag, "{field}");
    }
    let raw = SendFlags::LARGE_BLOCK | SendFlags::EMBED_DATA | SendFlags::COMPRESS | SendFlags::RAW;
    type Ask = fn(&mut ResumeStream<'_>);
    let asked: [(Ask, SendFlags); 4] = [
        (|stream| stream.large_blocks = true, SendFlags::LARGE_BLOCK),
        (|stream| stream.embed_data = true, SendFlags::EMBED_DATA),
        (|stream| stream.compressed = true, SendFlags::COMPRESS),
        (|stream| stream.raw = true, raw),
    ];
    for (ask, flags) in asked {
        let mut stream = ResumeStream::default();
        ask(&mut stream);
        assert_eq!(stream.flags(&decoded(&plain)), flags);
    }
}

#[test]
fn an_incremental_resume_starts_from_the_nearest_snapshot_or_bookmark_with_the_tokens_source() {
    let from = |resources: &[(&str, u64)], guids: &[(&str, u64)], bookmarks: &[&str]| {
        let mut list = fields("pool/fs@s2", S);
        list.push("fromguid", A).unwrap();
        let mut all = vec![("pool/fs@s2", S)];
        all.extend_from_slice(guids);
        let mut tree = vec![("pool", 1), ("pool/fs", 1), ("pool/fs@s2", 3), ("pool/fs/vol", 1)];
        tree.extend_from_slice(resources);
        let model = resume(model(&tree, &all, bookmarks), &token_of(&list), Asked::default()).unwrap();
        let beneath_a_snapshot = model.sent.iter().any(|(ioc, name, _)| {
            name.contains('@') && matches!(ioc, Ioc::SnapshotListNext | Ioc::DatasetListNext | Ioc::GetBookmarks)
        });
        assert!(!beneath_a_snapshot, "{:?}", model.sent);
        let beneath_a_volume = model
            .sent
            .iter()
            .any(|(ioc, name, _)| *ioc == Ioc::DatasetListNext && name.ends_with("/vol"));
        assert!(!beneath_a_volume, "{:?}", model.sent);
        let (_, sent) = sent(&model, Ioc::SendNew).unwrap();
        sent.lookup::<&str>("fromsnap").unwrap().to_owned()
    };
    assert_eq!(from(&[("pool/fs@s1", 2)], &[("pool/fs@s1", A)], &[]), "pool/fs@s1");
    assert_eq!(from(&[], &[("pool/fs#s1", A)], &["pool/fs#s1"]), "pool/fs#s1");
    assert_eq!(
        from(
            &[("pool/other", 1), ("pool/other@x", 2)],
            &[("pool/other@x", A), ("pool/fs#b", A)],
            &["pool/fs#b"]
        ),
        "pool/fs#b"
    );
    assert_eq!(
        from(
            &[("pool/fs/child", 1), ("pool/fs/child@x", 2)],
            &[("pool/fs/child@x", A), ("pool/fs#b", A)],
            &["pool/fs#b"]
        ),
        "pool/fs/child@x"
    );
}

fn refusal(result: Result<Model, Error>) -> ReplicationError {
    match result {
        Err(Error::Replication { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_resume_whose_snapshot_is_gone_or_changed_says_which_and_sends_nothing() {
    let tree = || {
        model(
            &[("pool", 1), ("pool/fs", 1), ("pool/fs@s", 2)],
            &[("pool/fs@s", 0x77)],
            &[],
        )
    };
    let (zfs, shared) = kernel(tree());
    let gone = |name: &str| {
        let token = token_of(&fields(name, S));
        let (_, writer) = io::pipe().unwrap();
        let e = zfs
            .resume_send(&ResumeSendArgs {
                stream: ResumeStream {
                    token: &token,
                    ..ResumeStream::default()
                },
                output: writer.as_fd(),
                progress: None,
            })
            .unwrap_err();
        assert_eq!(e.errno(), Some(Errno::ENOENT), "{e:?}");
        reason(e)
    };
    assert!(matches!(gone("pool/fs@t"), ReplicationError::ResumeSnapshotGone(name) if name == "pool/fs@t"));
    assert!(matches!(gone("pool/fs@s"), ReplicationError::ResumeSnapshotChanged(name) if name == "pool/fs@s"));
    assert!(matches!(gone("pool/f*s@a@b"), ReplicationError::ResumeSnapshotGone(_)));
    let model = state(&shared);
    assert!(sent(&model, Ioc::SendNew).is_none());
    assert!(
        !model.sent.iter().any(|(_, name, _)| name.contains('*')),
        "the kernel refuses a name that cannot be one: {:?}",
        model.sent
    );
    drop(model);
    let mut list = fields("pool/fs@s", 0x77);
    list.push("fromguid", A).unwrap();
    let reason = refusal(resume(tree(), &token_of(&list), Asked::default()));
    assert!(matches!(reason, ReplicationError::ResumeSourceGone(A)), "{reason:?}");
}

#[test]
fn a_resume_of_a_token_that_cannot_be_decoded_or_is_of_a_redacted_stream_is_refused() {
    let tree = || model(&[("pool/fs", 1), ("pool/fs@s", 2)], &[("pool/fs@s", S)], &[]);
    let reason = refusal(resume(tree(), "1-1-0-", Asked::default()));
    assert!(
        matches!(reason, ReplicationError::BadResumeToken(TokenError::Checksum)),
        "{reason:?}"
    );
    for field in ["redact_snaps", "book_redact_snaps"] {
        let mut list = fields("pool/fs@s", S);
        list.push(field, vec![1u64]).unwrap();
        let reason = refusal(resume(tree(), &token_of(&list), Asked::default()));
        assert!(matches!(reason, ReplicationError::RedactedResume), "{reason:?}");
    }
}

#[test]
fn the_estimate_of_a_resumed_send_is_of_what_is_left_without_the_saved_flag_the_kernel_refuses_there() {
    let mut list = fields("pool/fs@s", S);
    list.push("savedok", NvValue::Boolean).unwrap();
    list.push("embedok", NvValue::Boolean).unwrap();
    let progress = SendProgress::new();
    let asked = Asked {
        progress: Some(&progress),
        ..Asked::default()
    };
    let tree = model(&[("pool/fs", 1), ("pool/fs@s", 2)], &[("pool/fs@s", S)], &[]);
    let model = resume(tree, &token_of(&list), asked).unwrap();
    let (snapshot, space) = sent(&model, Ioc::SendSpace).unwrap();
    assert_eq!(snapshot, "pool/fs@s");
    assert_eq!(flags(&space), ["embedok"]);
    assert_eq!(
        (
            space.lookup::<u64>("resume_object").unwrap(),
            space.lookup::<u64>("resume_offset").unwrap(),
            space.lookup::<u64>("bytes").unwrap()
        ),
        (5, 0x2_0000, 1_234_567)
    );
    assert_eq!(flags(&sent(&model, Ioc::SendNew).unwrap().1), ["embedok", "savedok"]);
}
