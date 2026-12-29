// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CString;

use truenas_nvpair::{NvList, NvValue};

use super::*;
use crate::resource::encryption::ZIO_CRYPT_OFF;
use crate::snapshot::model::{Model, guid, kernel, names, prop_entry, reason};

fn string(s: &str) -> NvValue {
    NvValue::String(CString::new(s).unwrap())
}

fn short_names(list: &[(String, impl Sized)]) -> Vec<&str> {
    list.iter().map(|(name, _)| name.as_str()).collect()
}

#[test]
fn a_replication_header_lists_each_filesystem_parents_first_with_the_incremental_source_of_the_one_above() {
    let (zfs, _) = kernel(Model::new(
        &[
            ("pool/a", 1),
            ("pool/a@s1", 10),
            ("pool/a@s2", 20),
            ("pool/a/b", 2),
            ("pool/a/b@s1", 11),
            ("pool/a/b@s2", 21),
            ("pool/a/b/c", 3),
            ("pool/a/b/c@s1", 12),
            ("pool/a/b/c@s2", 22),
            ("pool/a/d", 4),
            ("pool/a/d@s2", 23),
        ],
        &[],
    ));
    let args = Gather {
        fs: "pool/a",
        from: Some("s1"),
        to: Some("s2"),
        recursive: true,
        replicate: true,
        snapshot_props: true,
        ..Gather::default()
    };
    let fss = gather(&zfs, &args).unwrap();
    let parents: Vec<(&str, u64)> = fss.iter().map(|fs| (fs.name.as_str(), fs.parent_from)).collect();
    assert_eq!(
        parents,
        [
            ("pool/a", 0),
            ("pool/a/b", guid("pool/a@s1")),
            ("pool/a/b/c", guid("pool/a/b@s1")),
            ("pool/a/d", guid("pool/a@s1")),
        ]
    );
    assert_eq!(fss[0].guid, guid("pool/a"));
    assert_eq!(
        fss[0].snaps,
        [
            ("s1".to_owned(), guid("pool/a@s1")),
            ("s2".to_owned(), guid("pool/a@s2"))
        ]
    );
    assert_eq!(short_names(&fss[3].snaps), ["s2"]);
    assert!(
        fss.iter()
            .all(|fs| fs.props.is_some() && fs.snapprops.len() == fs.snaps.len())
    );
}

#[test]
fn a_replication_leaves_out_a_filesystem_made_after_the_snapshot_above_it_and_fails_for_one_made_before() {
    let tree = [
        ("pool/a", 1),
        ("pool/a@s1", 10),
        ("pool/a/x", 5),
        ("pool/a/x@s1", 30),
        ("pool/a/x/y", 35),
        ("pool/a/z", 20),
    ];
    let args = Gather {
        fs: "pool/a",
        to: Some("s1"),
        recursive: true,
        replicate: true,
        doall: true,
        ..Gather::default()
    };
    let (zfs, _) = kernel(Model::new(&tree, &[]));
    let sent: Vec<String> = gather(&zfs, &args).unwrap().into_iter().map(|fs| fs.name).collect();
    assert_eq!(sent, ["pool/a", "pool/a/x"]);
    let mut older = tree.to_vec();
    older.push(("pool/a/old", 5));
    let (zfs, _) = kernel(Model::new(&older, &[]));
    let missing = reason(gather(&zfs, &args).unwrap_err());
    assert!(
        matches!(&missing, ReplicationError::MissingSnapshot(name) if name == "pool/a/old@s1"),
        "{missing:?}"
    );
}

#[test]
fn a_gathering_without_snapshot_properties_lists_snapshots_bare_and_keeps_no_snapprops() {
    let (zfs, model) = kernel(Model::new(&[("pool/a", 1), ("pool/a@s1", 10), ("pool/a@s2", 20)], &[]));
    let args = Gather {
        fs: "pool/a",
        from: Some("s1"),
        recursive: true,
        raw: true,
        replicate: true,
        props: true,
        ..Gather::default()
    };
    let fss = gather(&zfs, &args).unwrap();
    assert_eq!(short_names(&fss[0].snaps), ["s1", "s2"]);
    assert!(fss[0].snapprops.is_empty());
    let bare: Vec<bool> = crate::snapshot::model::state(&model)
        .listed
        .iter()
        .filter(|(ioc, ..)| *ioc == Ioc::SnapshotListNext)
        .map(|&(_, _, bare)| bare)
        .collect();
    assert!(!bare.is_empty() && bare.iter().all(|&bare| bare), "{bare:?}");
}

fn encrypted(root: &str) -> NvList {
    let mut props = NvList::new();
    props.push("encryption", prop_entry(NvValue::Uint64(8), None)).unwrap();
    props.push("encryptionroot", prop_entry(string(root), None)).unwrap();
    props
}

#[test]
fn an_encrypted_filesystem_goes_into_a_header_only_raw_and_its_encryption_root_is_marked() {
    let mut model = Model::new(
        &[
            ("pool/e", 1),
            ("pool/e@s", 10),
            ("pool/e/c", 2),
            ("pool/e/c@s", 10),
            ("pool/p", 1),
            ("pool/p@s", 10),
        ],
        &[],
    );
    model.props.insert("pool/e".to_owned(), encrypted("pool/e"));
    model.props.insert("pool/e/c".to_owned(), encrypted("pool/e"));
    let mut off = NvList::new();
    off.push("encryption", prop_entry(NvValue::Uint64(ZIO_CRYPT_OFF), None))
        .unwrap();
    model.props.insert("pool/p".to_owned(), off);
    let (zfs, _) = kernel(model);
    let args = |fs, raw| Gather {
        fs,
        to: Some("s"),
        recursive: true,
        replicate: true,
        doall: true,
        raw,
        ..Gather::default()
    };
    let roots: Vec<bool> = gather(&zfs, &args("pool/e", true))
        .unwrap()
        .iter()
        .map(|fs| fs.encryption_root)
        .collect();
    assert_eq!(roots, [true, false]);
    let refused = reason(gather(&zfs, &args("pool/e", false)).unwrap_err());
    assert!(
        matches!(&refused, ReplicationError::NeedsRaw(name) if name == "pool/e"),
        "{refused:?}"
    );
    assert!(!gather(&zfs, &args("pool/p", false)).unwrap()[0].encryption_root);
}

#[test]
fn a_header_of_intermediates_lists_the_snapshots_between_and_the_properties_of_those_after_the_source() {
    let (zfs, _) = kernel(Model::new(
        &[
            ("pool/f", 1),
            ("pool/f@s1", 10),
            ("pool/f@s2", 20),
            ("pool/f@s3", 30),
            ("pool/f@s4", 40),
        ],
        &[],
    ));
    let header = |from, doall| {
        let fss = gather(
            &zfs,
            &Gather {
                fs: "pool/f",
                from,
                to: Some("s3"),
                doall,
                props: true,
                snapshot_props: true,
                ..Gather::default()
            },
        )
        .unwrap();
        let fs = &fss[0];
        let lists = (short_names(&fs.snaps).join(" "), short_names(&fs.snapprops).join(" "));
        (lists, fs.parent_from, fs.props.is_some())
    };
    assert_eq!(header(Some("s2"), true), (("s2 s3".into(), "s3".into()), 0, true));
    assert_eq!(header(None, true), (("s1 s2 s3".into(), "s1 s2 s3".into()), 0, true));
    assert_eq!(header(None, false), (("s3".into(), "s3".into()), 0, true));
}

#[test]
fn a_stream_carries_the_properties_set_or_received_on_it_and_space_limits_without_a_source() {
    let own = Some("pool/f");
    let mut props = NvList::new();
    for (name, value, source) in [
        ("used", NvValue::Uint64(100), None),
        ("compression", NvValue::Uint64(15), own),
        ("atime", NvValue::Uint64(0), Some("pool")),
        ("mountpoint", string("/mnt/x"), Some("$recvd")),
        ("quota", NvValue::Uint64(0), None),
        ("refreservation", NvValue::Uint64(5), own),
        ("recordsize", NvValue::Uint64(4096), None),
        ("org.truenas:x", string("y"), own),
        ("iscsioptions", string("z"), own),
        ("unique", NvValue::Uint64(7), own),
        ("nonexistent", NvValue::Uint64(1), own),
        ("encryption", NvValue::Uint64(8), own),
    ] {
        props.push(name, prop_entry(value, source)).unwrap();
    }
    let kept = sendable_props(&props, "pool/f", false).unwrap();
    assert_eq!(
        names(&kept),
        [
            "compression",
            "mountpoint",
            "quota",
            "refreservation",
            "org.truenas:x",
            "iscsioptions"
        ]
    );
    assert_eq!(kept.get("compression"), Some(&NvValue::Uint64(15)));
    assert_eq!(kept.get("mountpoint"), Some(&string("/mnt/x")));
    let mut snapshot = NvList::new();
    snapshot.push("refquota", prop_entry(NvValue::Uint64(0), None)).unwrap();
    snapshot
        .push("org.truenas:x", prop_entry(string("y"), Some("pool/f@s")))
        .unwrap();
    snapshot
        .push("org.truenas:y", prop_entry(string("y"), Some("pool/f")))
        .unwrap();
    assert_eq!(
        names(&sendable_props(&snapshot, "pool/f@s", true).unwrap()),
        ["org.truenas:x"]
    );
    let mut mistyped = NvList::new();
    mistyped.push("compression", prop_entry(string("lz4"), own)).unwrap();
    assert!(sendable_props(&mistyped, "pool/f", false).is_err());
}

fn stream_fs(name: &str, snaps: &[(&str, u64)]) -> StreamFs {
    StreamFs {
        guid: guid(name),
        name: name.to_owned(),
        parent_from: 0,
        origin: None,
        props: None,
        encryption_root: false,
        snaps: snaps.iter().map(|&(snap, guid)| (snap.to_owned(), guid)).collect(),
        snapprops: Vec::new(),
        snapholds: None,
        origin_name: None,
        listed: Vec::new(),
    }
}

#[test]
fn a_header_list_names_its_parts_in_the_order_libzfs_packs_them_and_reads_back() {
    let mut props = NvList::new();
    props.push("compression", 15u64).unwrap();
    let mut user = NvList::new();
    user.push_string("org.truenas:x", "y").unwrap();
    let mut holds = NvList::new();
    holds.push("keep", 1u64).unwrap();
    let header = StreamHeader {
        from: Some("s1".to_owned()),
        to: "s2".to_owned(),
        recursive: false,
        raw: true,
        fss: vec![StreamFs {
            guid: 0xabc,
            parent_from: 7,
            origin: Some(9),
            props: Some(props),
            encryption_root: true,
            snapprops: vec![("s2".to_owned(), user)],
            snapholds: Some(holds),
            ..stream_fs("pool/f", &[("s1", 1), ("s2", 2)])
        }],
    };
    let list = header.clone().into_nvlist();
    assert_eq!(names(&list), ["fromsnap", "tosnap", "not_recursive", "raw", "fss"]);
    let Some(NvValue::Nvlist(fss)) = list.get("fss") else {
        panic!("no fss")
    };
    assert_eq!(names(fss), ["0xabc"]);
    let Some(NvValue::Nvlist(nvfs)) = fss.get("0xabc") else {
        panic!("no 0xabc")
    };
    assert_eq!(
        names(nvfs),
        [
            "name",
            "parentfromsnap",
            "origin",
            "props",
            "is_encroot",
            "snaps",
            "snapprops",
            "snapholds"
        ]
    );
    let read = NvList::unpack(&list.pack_xdr().unwrap()).unwrap();
    assert_eq!(StreamHeader::parse(&read).unwrap(), header);
    let recursive = StreamHeader {
        from: None,
        recursive: true,
        raw: false,
        fss: Vec::new(),
        ..header
    };
    assert_eq!(names(&recursive.into_nvlist()), ["tosnap", "fss"]);
}

#[test]
fn a_header_with_a_part_of_the_wrong_type_is_refused_by_the_name_of_the_part() {
    let refused = |edit: &dyn Fn(&mut NvList, &mut NvList)| {
        let mut nvfs = NvList::new();
        nvfs.push_string("name", "pool/f").unwrap();
        nvfs.push("snaps", NvList::new()).unwrap();
        let mut list = NvList::new();
        list.push_string("tosnap", "s").unwrap();
        edit(&mut list, &mut nvfs);
        let mut fss = NvList::new();
        fss.push("0x1", nvfs).unwrap();
        list.add("fss", fss).unwrap();
        StreamHeader::parse(&list).err()
    };
    assert_eq!(refused(&|_, _| {}), None);
    assert_eq!(
        refused(&|list, _| list.add("tosnap", 1u64).unwrap()),
        Some(StreamError::BadHeader("tosnap"))
    );
    assert_eq!(
        refused(&|_, nvfs| {
            nvfs.remove("snaps");
        }),
        Some(StreamError::BadHeader("snaps"))
    );
    assert_eq!(
        refused(&|_, nvfs| nvfs.add("name", 1u64).unwrap()),
        Some(StreamError::BadHeader("name"))
    );
    assert_eq!(
        refused(&|_, nvfs| nvfs.add("origin", string("x")).unwrap()),
        Some(StreamError::BadHeader("origin"))
    );
    let mut list = NvList::new();
    list.push_string("fss", "x").unwrap();
    assert_eq!(StreamHeader::parse(&list).err(), Some(StreamError::BadHeader("fss")));
}

#[test]
fn the_filesystem_of_a_snapshot_guid_is_the_first_header_entry_that_lists_it() {
    let fss = [
        stream_fs("pool/a", &[("s1", 1), ("s2", 2)]),
        stream_fs("pool/b", &[("s9", 2), ("s3", 3)]),
    ];
    let index = by_snapshot_guid(&fss);
    assert_eq!(index[&2], (0, "s2"));
    assert_eq!(index[&3], (1, "s3"));
    assert_eq!(index.len(), 3);
}
