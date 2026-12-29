// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::{PipeReader, Read, Write};
use std::os::fd::AsFd;
use std::sync::{Arc, Mutex};

use truenas_nvpair::{NvList, NvValue};
use truenas_ros::secrets::Secret;
use truenas_zfs_ioctl::testing::secret_memory;
use truenas_zfs_ioctl::{Errno, Ioc, REPLAY_RECORD_LEN};

use super::*;
use crate::KeyFormat;
use crate::replication::stream::{Begin, DRR_FLAG_CLONE, Fletcher4, end_record, write_compound_header};
use crate::resource::encryption::NewKeySource;
use crate::resource::{DMU_OST_ZFS, DMU_OST_ZVOL};
use crate::snapshot::model::{Input, Model, guid, kernel, prop_entry, reason, state, substream_begin};

fn begin(to_name: &str, to_guid: u64, from_guid: u64) -> Begin {
    substream_begin(to_name, DMU_OST_ZFS, to_guid, from_guid)
}

fn substream(begin: &Begin) -> Vec<u8> {
    let record = begin.encode().unwrap();
    let mut out = record.to_vec();
    out.resize(out.len() + begin.payload_len as usize, 0xa5);
    out.extend_from_slice(&end_record(Some(Fletcher4::of(&out))));
    out
}

fn compound(to_name: &str, header: Option<&StreamHeader>, features: StreamFeatures, streams: &[Vec<u8>]) -> Vec<u8> {
    let payload = header.map_or_else(Vec::new, |header| header.clone().into_nvlist().pack_xdr().unwrap());
    let record = Begin::compound(to_name.to_owned(), features, payload.len() as u32)
        .encode()
        .unwrap();
    let mut out = Vec::new();
    write_compound_header(&mut out, &record, &payload).unwrap();
    for stream in streams {
        out.extend_from_slice(stream);
    }
    out.extend_from_slice(&end_record(None));
    out
}

fn fs(name: &str, parent_from: u64, snaps: &[(&str, u64)]) -> StreamFs {
    StreamFs {
        guid: guid(name),
        name: name.to_owned(),
        parent_from,
        origin: None,
        props: None,
        encryption_root: false,
        snaps: snaps.iter().map(|&(name, guid)| (name.to_owned(), guid)).collect(),
        snapprops: Vec::new(),
        snapholds: None,
        origin_name: None,
        listed: Vec::new(),
    }
}

fn header(from: Option<&str>, to: &str, fss: Vec<StreamFs>) -> StreamHeader {
    StreamHeader {
        from: from.map(str::to_owned),
        to: to.to_owned(),
        recursive: true,
        raw: false,
        fss,
    }
}

fn index(prop: ZfsProp, value: &str) -> NvValue {
    NvValue::Uint64(prop.desc().index_value(value).unwrap())
}

fn encrypted(model: &mut Model, name: &str) {
    let mut props = NvList::new();
    props
        .push(
            "encryption",
            prop_entry(index(ZfsProp::Encryption, "aes-256-gcm"), Some(name)),
        )
        .unwrap();
    model.props.insert(name.to_owned(), props);
}

const TAIL: &[u8] = b"tail";

struct Run {
    zfs: Zfs,
    model: Arc<Mutex<Model>>,
    reader: PipeReader,
}

fn prepared(mut model: Model, stream: &[u8]) -> Run {
    let (reader, mut writer) = std::io::pipe().unwrap();
    writer.write_all(stream).unwrap();
    writer.write_all(TAIL).unwrap();
    model.input = Some(Input(Box::new(reader.try_clone().unwrap())));
    let (zfs, model) = kernel(model);
    Run { zfs, model, reader }
}

impl Run {
    fn args(&self, target: &'static str) -> ReceiveArgs<'_> {
        let mut args = ReceiveArgs::new(target, self.reader.as_fd());
        args.mount = false;
        args
    }

    fn rest(&self) -> Vec<u8> {
        let mut rest = Vec::new();
        self.reader.try_clone().unwrap().read_to_end(&mut rest).unwrap();
        rest
    }

    fn sent(&self, ioc: Ioc) -> Vec<(String, NvList)> {
        state(&self.model)
            .sent
            .iter()
            .filter(|(sent, ..)| *sent == ioc)
            .map(|(_, name, list)| (name.clone(), list.clone()))
            .collect()
    }

    fn exists(&self, name: &str) -> bool {
        state(&self.model).resources.contains_key(name)
    }

    fn renames(&self) -> Vec<(String, String)> {
        state(&self.model).renamed.clone()
    }
}

fn pool() -> Model {
    Model::new(&[("pool", 1)], &[])
}

fn incremental_target() -> Model {
    let mut model = Model::new(&[("pool", 1), ("pool/dst", 2), ("pool/dst@a", 3)], &[]);
    model.guids.insert("pool/dst@a".into(), 0xa);
    model
}

fn refusal(e: Error) -> (String, PropertyRefusal) {
    match e {
        Error::PropertyRefused { property, reason } => (property, reason),
        other => panic!("{other:?}"),
    }
}

fn received_name(list: &NvList) -> &str {
    list.lookup("snapname").unwrap()
}

fn local(list: &NvList) -> Vec<(String, NvValue)> {
    match list.get("localprops") {
        Some(NvValue::Nvlist(props)) => props
            .iter()
            .map(|pair| (pair.name_str().unwrap().to_owned(), pair.value().clone()))
            .collect(),
        None => Vec::new(),
        Some(other) => panic!("{other:?}"),
    }
}

fn string(text: &str) -> NvValue {
    NvValue::String(std::ffi::CString::new(text).unwrap())
}

#[test]
fn a_full_stream_is_received_under_the_target_with_the_snapshot_name_sent_through_the_parent() {
    let run = prepared(pool(), &substream(&begin("src/fs@s1", 0x51, 0)));
    let summary = run.zfs.receive(&run.args("pool/dst")).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(recv.len(), 1);
    assert_eq!(recv[0].0, "pool");
    assert_eq!(received_name(&recv[0].1), "pool/dst@s1");
    for absent in ["props", "localprops", "origin", "force", "resumable", "hidden_args"] {
        assert!(!recv[0].1.contains(absent), "{absent}");
    }
    assert_eq!(summary.received, ["pool/dst@s1"]);
    assert_eq!(summary.bytes_read, REPLAY_RECORD_LEN as u64);
    assert_eq!(state(&run.model).guid_of("pool/dst@s1"), 0x51);
    assert_eq!(state(&run.model).history(), ["p: zfs receive pool/dst"]);
    assert_eq!(run.rest(), TAIL);
}

#[test]
fn a_target_naming_a_snapshot_receives_one_stream_as_that_snapshot_and_refuses_a_recursive_one() {
    let run = prepared(pool(), &substream(&begin("src/fs@s1", 0x51, 0)));
    run.zfs.receive(&run.args("pool/dst@mine")).unwrap();
    assert_eq!(received_name(&run.sent(Ioc::RecvNew)[0].1), "pool/dst@mine");
    let header = header(None, "s1", vec![fs("src/fs", 0, &[("s1", 0x51)])]);
    let stream = compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &[]);
    let run = prepared(pool(), &stream);
    let e = run.zfs.receive(&run.args("pool/dst@mine")).unwrap_err();
    assert!(matches!(reason(e), ReplicationError::SnapshotForMany));
}

#[test]
fn an_incremental_stream_goes_into_its_filesystem_which_must_exist() {
    let run = prepared(incremental_target(), &substream(&begin("src/fs@b", 0xb, 0xa)));
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(recv[0].0, "pool/dst");
    assert_eq!(received_name(&recv[0].1), "pool/dst@b");
    let run = prepared(pool(), &substream(&begin("src/fs@b", 0xb, 0xa)));
    let e = run.zfs.receive(&run.args("pool/dst")).unwrap_err();
    assert!(matches!(reason(e), ReplicationError::NoDestination(name) if name == "pool/dst"));
    assert!(run.sent(Ioc::RecvNew).is_empty());
}

#[test]
fn a_new_filesystem_or_volume_needs_a_parent_filesystem() {
    let model = Model::new(&[("pool", 1), ("pool/vol", 2)], &["pool/vol"]);
    let run = prepared(model, &substream(&begin("src/fs@s1", 0x51, 0)));
    let e = run.zfs.receive(&run.args("pool/missing/dst")).unwrap_err();
    assert!(matches!(reason(e), ReplicationError::NoParent(name) if name == "pool/missing"));
    let model = Model::new(&[("pool", 1), ("pool/vol", 2)], &["pool/vol"]);
    let run = prepared(model, &substream(&begin("src/fs@s1", 0x51, 0)));
    let e = run.zfs.receive(&run.args("pool/vol/dst")).unwrap_err();
    assert!(matches!(reason(e), ReplicationError::ParentNotFilesystem(name) if name == "pool/vol"));
    assert!(run.sent(Ioc::RecvNew).is_empty());
}

#[test]
fn a_full_stream_replaces_an_existing_filesystem_only_when_forced_and_without_snapshots() {
    let existing = || Model::new(&[("pool", 1), ("pool/dst", 2)], &[]);
    let run = prepared(existing(), &substream(&begin("src/fs@s1", 0x51, 0)));
    let e = run.zfs.receive(&run.args("pool/dst")).unwrap_err();
    assert!(matches!(reason(e), ReplicationError::NeedsForce(name) if name == "pool/dst"));
    let mut model = existing();
    model.resources.insert("pool/dst@old".into(), (DMU_OST_ZFS, 3));
    let run = prepared(model, &substream(&begin("src/fs@s1", 0x51, 0)));
    let mut args = run.args("pool/dst");
    args.force = true;
    let e = run.zfs.receive(&args).unwrap_err();
    assert!(matches!(reason(e), ReplicationError::HasSnapshots(name) if name == "pool/dst@old"));
    let run = prepared(existing(), &substream(&begin("src/fs@s1", 0x51, 0)));
    let mut args = run.args("pool/dst");
    args.force = true;
    run.zfs.receive(&args).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(recv[0].0, "pool/dst");
    assert!(recv[0].1.contains("force"));
    assert_eq!(state(&run.model).history(), ["p: zfs receive -F pool/dst"]);
}

#[test]
fn a_resumable_receive_asks_the_kernel_to_keep_what_breaks_off_and_logs_s_after_f() {
    let run = prepared(pool(), &substream(&begin("src/fs@s1", 0x51, 0)));
    let mut args = run.args("pool/dst");
    args.force = true;
    args.resumable = true;
    run.zfs.receive(&args).unwrap();
    assert!(run.sent(Ioc::RecvNew)[0].1.contains("resumable"));
    assert_eq!(state(&run.model).history(), ["p: zfs receive -F -s pool/dst"]);
}

type Expected = fn(&ReplicationError) -> bool;

type Destination = (&'static str, Begin, fn(&mut Model), bool, Expected);

#[test]
fn an_existing_destination_is_refused_as_zfs_receive_refuses_it() {
    let mut volume = begin("src/vol@s1", 0x51, 0);
    volume.objset_type = DMU_OST_ZVOL;
    let mut raw = begin("src/fs@s2", 0x52, 0x51);
    raw.features = StreamFeatures::RAW;
    raw.payload_len = 8;
    let mut resuming = begin("src/fs@s1", 0x51, 0);
    resuming.features = StreamFeatures::RESUMING;
    resuming.payload_len = 8;
    let full = begin("src/fs@s1", 0x51, 0);
    let cases: Vec<Destination> = vec![
        (
            "pool",
            volume.clone(),
            |_| {},
            true,
            |r| matches!(r, ReplicationError::VolumeOverRoot(_)),
        ),
        (
            "pool/dst",
            volume,
            |model| {
                model.resources.insert("pool/dst/child".into(), (DMU_OST_ZFS, 3));
            },
            true,
            |r| matches!(r, ReplicationError::VolumeOverChildren(child) if child == "pool/dst/child"),
        ),
        (
            "pool/dst",
            full.clone(),
            |model| {
                model.origins.insert("pool/dst".into(), "pool/o@s".into());
            },
            true,
            |r| matches!(r, ReplicationError::IsClone(_)),
        ),
        (
            "pool/dst",
            full,
            |model| encrypted(model, "pool/dst"),
            true,
            |r| matches!(r, ReplicationError::ForceOverEncrypted(_)),
        ),
        (
            "pool/dst",
            raw,
            |_| {},
            false,
            |r| matches!(r, ReplicationError::RawOverUnencrypted(_)),
        ),
        (
            "pool/dst",
            resuming,
            |_| {},
            false,
            |r| matches!(r, ReplicationError::ResumeExists(_)),
        ),
    ];
    for (target, begin, setup, force, expected) in cases {
        let mut model = Model::new(&[("pool", 1), ("pool/dst", 2)], &[]);
        setup(&mut model);
        let run = prepared(model, &substream(&begin));
        let mut args = run.args(target);
        args.force = force;
        let got = reason(run.zfs.receive(&args).unwrap_err());
        assert!(expected(&got), "{target} {got:?}");
        assert!(run.sent(Ioc::RecvNew).is_empty());
    }
}

#[test]
fn a_clone_stream_is_received_as_a_clone_of_the_snapshot_with_its_origins_guid() {
    let mut model = Model::new(&[("pool", 1), ("pool/src", 2), ("pool/src@o", 3)], &[]);
    model.guids.insert("pool/src@o".into(), 0x0a);
    let mut clone = begin("x/c@s", 0xc, 0x0a);
    clone.flags = DRR_FLAG_CLONE;
    let run = prepared(model, &substream(&clone));
    run.zfs.receive(&run.args("pool/c")).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(recv[0].1.lookup::<&str>("origin").unwrap(), "pool/src@o");
    assert_eq!(recv[0].0, "pool");
    let run = prepared(pool(), &substream(&clone));
    let e = run.zfs.receive(&run.args("pool/c")).unwrap_err();
    assert!(matches!(reason(e), ReplicationError::NoCloneOrigin(name) if name == "pool/c@s"));
}

#[test]
fn an_origin_given_makes_an_incremental_stream_a_new_clone_of_it_and_must_exist() {
    let mut model = Model::new(&[("pool", 1), ("pool/src", 2), ("pool/src@o", 3)], &[]);
    model.guids.insert("pool/src@o".into(), 0x0a);
    let run = prepared(model, &substream(&begin("x/c@s", 0xc, 0x0a)));
    let mut args = run.args("pool/c");
    args.origin = Some("pool/src@o");
    run.zfs.receive(&args).unwrap();
    assert_eq!(
        run.sent(Ioc::RecvNew)[0].1.lookup::<&str>("origin").unwrap(),
        "pool/src@o"
    );
    assert_eq!(
        state(&run.model).history(),
        ["p: zfs receive pool/c (with -o property overrides)"]
    );
    let run = prepared(pool(), &substream(&begin("x/c@s", 0xc, 0x0a)));
    let mut args = run.args("pool/c");
    args.origin = Some("pool/src@o");
    let e = run.zfs.receive(&args).unwrap_err();
    assert!(matches!(reason(e), ReplicationError::NoOrigin(name) if name == "pool/src@o"));
}

#[test]
fn an_origin_given_with_a_compound_stream_is_refused_rather_than_ignored() {
    let model = Model::new(&[("pool", 1), ("pool/src", 2), ("pool/src@o", 3)], &[]);
    let header = header(None, "s1", vec![fs("src/fs", 0, &[("s1", 0x11)])]);
    let streams = [substream(&begin("src/fs@s1", 0x11, 0))];
    let run = prepared(
        model,
        &compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &streams),
    );
    let mut args = run.args("pool/c");
    args.origin = Some("pool/src@o");
    let got = reason(run.zfs.receive(&args).unwrap_err());
    assert!(matches!(got, ReplicationError::OriginForCompound), "{got:?}");
    assert!(run.sent(Ioc::RecvNew).is_empty());
    assert!(!run.exists("pool/c"));
}

#[test]
fn a_guid_is_looked_for_beneath_each_ancestor_in_turn_without_searching_a_part_twice() {
    let mut model = Model::new(
        &[
            ("pool", 1),
            ("pool/a", 2),
            ("pool/a@s", 3),
            ("pool/a/a", 4),
            ("pool/b", 5),
            ("pool/b@s", 6),
        ],
        &[],
    );
    model.guids.insert("pool/a@s".into(), 0x77);
    model.guids.insert("pool/b@s".into(), 0x88);
    let (zfs, model) = kernel(model);
    assert_eq!(
        zfs.guid_to_name("pool/a/a/x", 0x77).unwrap().as_deref(),
        Some("pool/a@s")
    );
    assert_eq!(
        zfs.guid_to_name("pool/a/a/x", 0x88).unwrap().as_deref(),
        Some("pool/b@s")
    );
    assert_eq!(zfs.guid_to_name("pool/a/a/x", 0x99).unwrap(), None);
    let lists = state(&model)
        .listed
        .iter()
        .filter(|(ioc, name, _)| *ioc == Ioc::SnapshotListNext && name == "pool/a/a")
        .count();
    assert_eq!(lists, 3, "pool/a/a is listed once for each search");
}

#[test]
fn a_guid_of_zero_is_no_objset_s_and_is_not_looked_for() {
    let zfs = Zfs::fake(|ioc, _, _, _| panic!("{ioc} was sent to look for a GUID of zero"));
    assert_eq!(zfs.guid_to_name("pool/a/b", 0).unwrap(), None);
    assert_eq!(zfs.guid_to_name_or_bookmark("pool/a/b", 0).unwrap(), None);
}

#[test]
fn a_received_hold_tag_the_kernel_cannot_store_is_left_out_rather_than_stopping_the_pool() {
    let mut top = fs("src/fs", 0, &[("s1", 0x11)]);
    let longest = "a".repeat(255);
    let mut tags = NvList::new();
    for tag in ["keep", "", &longest, &"a".repeat(256)] {
        tags.push(tag, 1_700_000_000u64).unwrap();
    }
    let mut holds = NvList::new();
    holds.push("s1", NvValue::Nvlist(tags)).unwrap();
    top.snapholds = Some(holds);
    let header = header(None, "s1", vec![top]);
    let streams = [substream(&begin("src/fs@s1", 0x11, 0))];
    let run = prepared(
        pool(),
        &compound("src/fs@s1", Some(&header), StreamFeatures::HOLDS, &streams),
    );
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    let held: Vec<NvValue> = run
        .sent(Ioc::Hold)
        .iter()
        .flat_map(|(_, list)| {
            let holds: &NvList = list.lookup("holds").unwrap();
            holds.iter().map(|pair| pair.value().clone()).collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(held, [string("keep"), string(&longest)]);
}

#[test]
fn received_properties_too_long_to_store_or_to_read_their_resource_with_once_stored_are_left_out_and_reported() {
    let longest = format!("user:{}", "a".repeat(242));
    let unreadable = format!("user:{}", "a".repeat(243));
    let too_long = format!("user:{}", "a".repeat(245));
    let mut sent = NvList::new();
    sent.push_string(&longest, "x").unwrap();
    sent.push_string(&unreadable, "x").unwrap();
    sent.push_string(&too_long, "x").unwrap();
    let mut top = fs("src/fs", 0, &[("s1", 0x11)]);
    top.props = Some(sent.clone());
    top.snapprops = vec![("s1".into(), sent)];
    let header = header(None, "s1", vec![top]);
    let streams = [substream(&begin("src/fs@s1", 0x11, 0))];
    let run = prepared(
        pool(),
        &compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &streams),
    );
    let summary = run.zfs.receive(&run.args("pool/dst")).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    let received: &NvList = recv[0].1.lookup("props").unwrap();
    assert!(received.contains(&longest));
    assert!(!received.contains(&unreadable) && !received.contains(&too_long));
    let set = run.sent(Ioc::SetProp);
    assert!(set[0].1.contains(&longest));
    assert!(!set[0].1.contains(&unreadable) && !set[0].1.contains(&too_long));
    let errors: Vec<(&str, &str, Errno)> = summary
        .property_errors
        .iter()
        .map(|error| (error.resource.as_str(), error.property.as_str(), error.errno))
        .collect();
    assert_eq!(
        errors,
        [
            ("pool/dst", unreadable.as_str(), Errno::ENAMETOOLONG),
            ("pool/dst", too_long.as_str(), Errno::ENAMETOOLONG),
            ("pool/dst@s1", unreadable.as_str(), Errno::ENAMETOOLONG),
            ("pool/dst@s1", too_long.as_str(), Errno::ENAMETOOLONG),
        ]
    );
}

#[test]
fn a_user_property_too_long_to_be_marked_inherited_cannot_be_set_or_excluded_for_a_receive() {
    let run = prepared(pool(), &[]);
    let mut args = run.args("pool/dst");
    let longest = format!("user:{}", "a".repeat(242));
    let too_long = format!("user:{}", "a".repeat(243));
    args.exclude(&longest).unwrap();
    args.set(&longest, "x").unwrap();
    let excluded = args.exclude(&too_long).err().unwrap();
    assert_eq!(refusal(excluded), (too_long.clone(), PropertyRefusal::TooLongToInherit));
    let set = args.set(&too_long, "x").err().unwrap();
    assert_eq!(refusal(set), (too_long, PropertyRefusal::TooLongToInherit));
}

#[test]
fn a_compound_streams_filesystems_go_beneath_the_target_with_the_properties_sent_and_encryption_off() {
    let mut top = fs("src/fs", 0, &[("s1", 0x11)]);
    let mut sent = NvList::new();
    sent.push("compression", 15u64).unwrap();
    sent.push_string("keylocation", "file:///k").unwrap();
    top.props = Some(sent);
    let mut child = fs("src/fs/child", 0x11, &[("s1", 0x21)]);
    child.props = Some(NvList::new());
    let header = header(None, "s1", vec![top, child]);
    let streams = [
        substream(&begin("src/fs@s1", 0x11, 0)),
        substream(&begin("src/fs/child@s1", 0x21, 0)),
    ];
    let run = prepared(
        pool(),
        &compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &streams),
    );
    let summary = run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert_eq!(summary.received, ["pool/dst@s1", "pool/dst/child@s1"]);
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(recv[0].0, "pool");
    assert_eq!(recv[1].0, "pool/dst");
    assert_eq!(received_name(&recv[1].1), "pool/dst/child@s1");
    let props: &NvList = recv[0].1.lookup("props").unwrap();
    assert_eq!(props.lookup::<u64>("compression").unwrap(), 15);
    assert!(!props.contains("keylocation"));
    for (_, list) in &recv {
        assert_eq!(local(list), [("encryption".to_owned(), NvValue::Uint64(2))]);
    }
    assert_eq!(summary.bytes_read, 2 * REPLAY_RECORD_LEN as u64);
    assert_eq!(run.rest(), TAIL);
}

#[test]
fn properties_set_go_with_their_values_to_the_top_and_are_inherited_beneath_and_excluded_ones_everywhere() {
    let mut top = fs("src/fs", 0, &[("s1", 0x11)]);
    top.props = Some(NvList::new());
    let mut child = fs("src/fs/child", 0x11, &[("s1", 0x21)]);
    child.props = Some(NvList::new());
    let header = header(None, "s1", vec![top, child]);
    let streams = [
        substream(&begin("src/fs@s1", 0x11, 0)),
        substream(&begin("src/fs/child@s1", 0x21, 0)),
    ];
    let run = prepared(
        pool(),
        &compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &streams),
    );
    let mut args = run.args("pool/dst");
    args.set("compression", "lz4").unwrap();
    args.set("user:note", "x").unwrap();
    args.exclude("atime").unwrap();
    args.exclude("encryption").unwrap();
    run.zfs.receive(&args).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(
        local(&recv[0].1),
        [
            ("atime".to_owned(), NvValue::Boolean),
            ("encryption".to_owned(), NvValue::Boolean),
            ("compression".to_owned(), index(ZfsProp::Compression, "lz4")),
            ("user:note".to_owned(), string("x")),
        ]
    );
    assert_eq!(
        local(&recv[1].1),
        [
            ("atime".to_owned(), NvValue::Boolean),
            ("encryption".to_owned(), NvValue::Boolean),
            ("compression".to_owned(), NvValue::Boolean),
            ("user:note".to_owned(), NvValue::Boolean),
        ]
    );
    assert_eq!(
        state(&run.model).history(),
        ["p: zfs receive pool/dst (with -o property overrides)"]
    );
}

#[test]
fn an_excluded_property_not_inherited_is_left_out_of_those_received_and_one_set_on_the_target_is_left_alone() {
    let mut sent = NvList::new();
    sent.push("quota", 1000u64).unwrap();
    sent.push("compression", 15u64).unwrap();
    let mut top = fs("src/fs", 0, &[("s1", 0x11), ("s2", 0x12)]);
    top.props = Some(sent);
    let header = header(Some("s1"), "s2", vec![top]);
    let mut model = Model::new(&[("pool", 1), ("pool/dst", 2), ("pool/dst@s1", 3)], &[]);
    model.guids.insert("pool/dst@s1".into(), 0x11);
    let mut props = NvList::new();
    props.push("compression", prop_entry(15u64, Some("pool/dst"))).unwrap();
    props.push("atime", prop_entry(0u64, Some("pool"))).unwrap();
    model.props.insert("pool/dst".into(), props);
    let streams = [substream(&begin("src/fs@s2", 0x12, 0x11))];
    let run = prepared(
        model,
        &compound("src/fs@s2", Some(&header), StreamFeatures::empty(), &streams),
    );
    let mut args = run.args("pool/dst");
    args.exclude("quota").unwrap();
    args.exclude("compression").unwrap();
    args.exclude("atime").unwrap();
    run.zfs.receive(&args).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    let received: &NvList = recv[0].1.lookup("props").unwrap();
    assert!(!received.contains("quota"));
    assert!(received.contains("compression"));
    assert_eq!(local(&recv[0].1), [("atime".to_owned(), NvValue::Boolean)]);
}

#[test]
fn encryption_cannot_be_set_or_excluded_for_a_raw_stream_nor_set_for_an_incremental_one() {
    let mut raw = begin("src/fs@s1", 0x51, 0);
    raw.features = StreamFeatures::RAW;
    raw.payload_len = 8;
    for exclude in [false, true] {
        let run = prepared(pool(), &substream(&raw));
        let mut args = run.args("pool/dst");
        match exclude {
            true => args.exclude("encryption").unwrap(),
            false => args.set("encryption", "on").unwrap(),
        };
        let (property, why) = refusal(run.zfs.receive(&args).unwrap_err());
        assert_eq!((property.as_str(), why), ("encryption", PropertyRefusal::NotForRaw));
    }
    let run = prepared(incremental_target(), &substream(&begin("src/fs@b", 0xb, 0xa)));
    let mut args = run.args("pool/dst");
    args.set("encryption", "on").unwrap();
    let (property, why) = refusal(run.zfs.receive(&args).unwrap_err());
    assert_eq!(
        (property.as_str(), why),
        ("encryption", PropertyRefusal::NotForIncremental)
    );
    assert!(run.sent(Ioc::RecvNew).is_empty());
    let model = Model::new(&[("pool", 1), ("pool/dst", 2)], &[]);
    let run = prepared(model, &substream(&begin("src/fs@s1", 0x51, 0)));
    let mut args = run.args("pool/dst");
    args.force = true;
    args.set("encryption", "on").unwrap();
    let (property, why) = refusal(run.zfs.receive(&args).unwrap_err());
    assert_eq!((property.as_str(), why), ("encryption", PropertyRefusal::CreationOnly));
}

#[test]
fn a_new_key_makes_what_a_full_stream_creates_an_encryption_root_with_its_key_sent_hidden() {
    if !secret_memory() {
        return;
    }
    let run = prepared(pool(), &substream(&begin("src/fs@s1", 0x51, 0)));
    let raw: Vec<u8> = (100..132).collect();
    let secret = Secret::new(&raw).unwrap();
    let mut args = run.args("pool/dst");
    args.encryption = Some(NewEncryption::new(KeyFormat::Raw, NewKeySource::Key(&secret)));
    run.zfs.receive(&args).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(
        local(&recv[0].1),
        [
            ("encryption".to_owned(), index(ZfsProp::Encryption, "on")),
            ("keyformat".to_owned(), index(ZfsProp::Keyformat, "raw")),
            ("keylocation".to_owned(), string("prompt")),
        ]
    );
    let hidden: &NvList = recv[0].1.lookup("hidden_args").unwrap();
    assert!(hidden.contains("wkeydata"));
}

#[test]
fn encryption_without_a_key_of_its_own_is_refused_where_zfs_crypto_create_and_zfs_valid_proplist_refuse_it() {
    let refused = |model: Model, stream: Begin, property: &str, value: &str| {
        let run = prepared(model, &substream(&stream));
        let mut args = run.args("pool/dst");
        args.set(property, value).unwrap();
        let (name, why) = refusal(run.zfs.receive(&args).unwrap_err());
        assert!(matches!(why, PropertyRefusal::BadValue(_)), "{why:?}");
        assert!(run.sent(Ioc::RecvNew).is_empty());
        name
    };
    let full = || begin("src/fs@s1", 0x51, 0);
    let beneath_encrypted = || {
        let mut model = pool();
        encrypted(&mut model, "pool");
        model
    };
    assert_eq!(refused(pool(), full(), "encryption", "on"), "encryption");
    assert_eq!(refused(pool(), full(), "keylocation", "file:///k"), "encryption");
    assert_eq!(
        refused(beneath_encrypted(), full(), "keylocation", "file:///k"),
        "keylocation"
    );
    let incremental = || begin("src/fs@b", 0xb, 0xa);
    assert_eq!(
        refused(incremental_target(), incremental(), "keylocation", "file:///k"),
        "keylocation"
    );
    let mut model = incremental_target();
    encrypted(&mut model, "pool/dst");
    assert_eq!(refused(model, incremental(), "keylocation", "none"), "keylocation");
}

#[test]
fn a_filesystem_beneath_an_encrypted_parent_may_be_received_unencrypted() {
    let mut model = pool();
    encrypted(&mut model, "pool");
    let run = prepared(model, &substream(&begin("src/fs@s1", 0x51, 0)));
    let mut args = run.args("pool/dst");
    args.set("encryption", "off").unwrap();
    run.zfs.receive(&args).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(local(&recv[0].1), [("encryption".to_owned(), NvValue::Uint64(2))]);
    assert!(!recv[0].1.contains("hidden_args"));
}

#[test]
fn a_compound_header_with_another_checksum_is_refused_before_anything_is_received() {
    let sent = substream(&begin("src/fs@s1", 0x51, 0));
    let mut stream = compound("src/fs@s1", None, StreamFeatures::empty(), &[sent]);
    stream[REPLAY_RECORD_LEN + 8] ^= 1;
    let run = prepared(pool(), &stream);
    let refused = reason(run.zfs.receive(&run.args("pool/dst")).unwrap_err());
    assert!(
        matches!(refused, ReplicationError::BadStream(StreamError::HeaderChecksum)),
        "{refused:?}"
    );
    assert!(run.sent(Ioc::RecvNew).is_empty());
}

#[test]
fn a_kernel_refusal_is_reported_with_the_reason_that_zfs_receive_gives_for_it() {
    let with_token = || {
        let mut model = incremental_target();
        let mut props = NvList::new();
        props
            .push("receive_resume_token", prop_entry(string("1-abc"), Some("-")))
            .unwrap();
        model.props.insert("pool/dst".into(), props);
        model
    };
    let cases: Vec<(Model, Errno, bool, Expected)> = vec![
        (
            incremental_target(),
            Errno::ENODEV,
            false,
            |r| matches!(r, ReplicationError::SourceMismatch(n) if n == "pool/dst"),
        ),
        (
            incremental_target(),
            Errno::ETXTBSY,
            false,
            |r| matches!(r, ReplicationError::Modified(n) if n == "pool/dst"),
        ),
        (incremental_target(), Errno::EACCES, false, |r| {
            matches!(r, ReplicationError::KeyNotLoaded(_))
        }),
        (
            incremental_target(),
            Errno::EEXIST,
            false,
            |r| matches!(r, ReplicationError::Exists(n) if n == "pool/dst@b"),
        ),
        (incremental_target(), Errno::EDQUOT, false, |r| {
            matches!(r, ReplicationError::QuotaExceeded(_))
        }),
        (incremental_target(), Errno::ENOTSUP, false, |r| {
            matches!(r, ReplicationError::PoolNeedsUpgrade)
        }),
        (
            incremental_target(),
            Errno::ZFS_ERR_STREAM_LARGE_BLOCK_MISMATCH,
            false,
            |r| matches!(r, ReplicationError::LargeBlockMismatch),
        ),
        (incremental_target(), Errno::ZFS_ERR_STREAM_TRUNCATED, true, |r| {
            matches!(
                r,
                ReplicationError::Incomplete {
                    checksum: false,
                    resume_token: None,
                    ..
                }
            )
        }),
        (
            with_token(),
            Errno::ECKSUM,
            true,
            |r| matches!(r, ReplicationError::Incomplete { checksum: true, resume_token: Some(t), .. } if t == "1-abc"),
        ),
        (with_token(), Errno::ECKSUM, false, |r| {
            matches!(r, ReplicationError::Incomplete { resume_token: None, .. })
        }),
        (with_token(), Errno::EBUSY, false, |r| {
            matches!(r, ReplicationError::PartiallyComplete(_))
        }),
        (
            pool(),
            Errno::EEXIST,
            false,
            |r| matches!(r, ReplicationError::Exists(n) if n == "pool/dst"),
        ),
    ];
    for (mut model, errno, resumable, expected) in cases {
        model.failing = Some((Ioc::RecvNew, errno));
        let stream = match model.resources.contains_key("pool/dst") {
            true => begin("src/fs@b", 0xb, 0xa),
            false => begin("src/fs@b", 0xb, 0),
        };
        let run = prepared(model, &substream(&stream));
        let mut args = run.args("pool/dst");
        args.resumable = resumable;
        let got = reason(run.zfs.receive(&args).unwrap_err());
        assert!(expected(&got), "{errno:?} {got:?}");
    }
    let mut model = incremental_target();
    model.failing = Some((Ioc::RecvNew, Errno::EBUSY));
    let run = prepared(model, &substream(&begin("src/fs@b", 0xb, 0xa)));
    let e = run.zfs.receive(&run.args("pool/dst")).unwrap_err();
    assert_eq!(e.errno(), Some(Errno::EBUSY));
    assert!(matches!(e, Error::Ioctl(_)), "{e:?}");
}

#[test]
fn a_refused_stream_with_embedded_data_is_blamed_on_encryption_only_where_the_target_is_or_would_be_encrypted() {
    let encrypted_parent = || {
        let mut model = pool();
        encrypted(&mut model, "pool");
        model
    };
    let encrypted_target = || {
        let mut model = incremental_target();
        encrypted(&mut model, "pool/dst");
        model
    };
    let cases: [(Model, u64, bool); 4] = [
        (pool(), 0, false),
        (encrypted_parent(), 0, true),
        (incremental_target(), 0xa, false),
        (encrypted_target(), 0xa, true),
    ];
    for (mut model, from, blamed) in cases {
        model.failing = Some((Ioc::RecvNew, Errno::EINVAL));
        let mut stream = begin("src/fs@b", 0xb, from);
        stream.features = StreamFeatures::EMBED_DATA;
        let run = prepared(model, &substream(&stream));
        let e = run.zfs.receive(&run.args("pool/dst")).unwrap_err();
        assert_eq!(e.errno(), Some(Errno::EINVAL), "{e:?}");
        let embedded = matches!(
            e,
            Error::Replication {
                reason: ReplicationError::EmbeddedIntoEncrypted(_),
                ..
            }
        );
        assert_eq!(embedded, blamed, "{from:#x} {e:?}");
    }
}

#[test]
fn a_raw_refusal_says_whether_the_key_could_not_be_made_or_does_not_match() {
    let mut full = begin("src/fs@s1", 0x51, 0);
    full.features = StreamFeatures::RAW;
    full.payload_len = 8;
    let mut model = pool();
    model.failing = Some((Ioc::RecvNew, Errno::EACCES));
    let run = prepared(model, &substream(&full));
    let got = reason(run.zfs.receive(&run.args("pool/dst")).unwrap_err());
    assert!(matches!(got, ReplicationError::NewKeyFailed(_)), "{got:?}");
    let mut incremental = begin("src/fs@b", 0xb, 0xa);
    incremental.features = StreamFeatures::RAW;
    incremental.payload_len = 8;
    let mut model = incremental_target();
    encrypted(&mut model, "pool/dst");
    model.failing = Some((Ioc::RecvNew, Errno::EACCES));
    let run = prepared(model, &substream(&incremental));
    let got = reason(run.zfs.receive(&run.args("pool/dst")).unwrap_err());
    assert!(matches!(got, ReplicationError::KeyMismatch(_)), "{got:?}");
}

#[test]
fn a_snapshot_the_target_has_is_read_past_and_the_stream_stays_in_step() {
    let mut model = Model::new(
        &[("pool", 1), ("pool/dst", 2), ("pool/dst@s0", 3), ("pool/dst@s1", 4)],
        &[],
    );
    model.guids.insert("pool/dst@s0".into(), 0x10);
    model.guids.insert("pool/dst@s1".into(), 0x11);
    let streams = [
        substream(&begin("src/fs@s1", 0x11, 0x10)),
        substream(&begin("src/fs@s2", 0x12, 0x11)),
    ];
    let run = prepared(model, &compound("src/fs@s2", None, StreamFeatures::empty(), &streams));
    let summary = run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert_eq!(summary.skipped, ["pool/dst@s1"]);
    assert_eq!(summary.received, ["pool/dst@s2"]);
    assert_eq!(state(&run.model).guid_of("pool/dst@s2"), 0x12);
    assert_eq!(run.rest(), TAIL);
}

#[test]
fn a_raw_snapshot_the_target_has_is_read_past_only_before_the_kernel_reads_its_payload() {
    let mut model = Model::new(&[("pool", 1), ("pool/dst", 2), ("pool/dst@other", 3)], &[]);
    model.guids.insert("pool/dst@other".into(), 0x11);
    encrypted(&mut model, "pool/dst");
    model.failing = Some((Ioc::RecvNew, Errno::EEXIST));
    let mut raw = begin("src/fs@s1", 0x11, 0x10);
    raw.features = StreamFeatures::RAW;
    raw.payload_len = 24;
    let run = prepared(model, &substream(&raw));
    let got = reason(run.zfs.receive(&run.args("pool/dst")).unwrap_err());
    assert!(matches!(got, ReplicationError::Exists(_)), "{got:?}");
}

#[test]
fn a_raw_snapshot_the_target_has_is_read_past_before_the_kernel_reads_its_payload() {
    let mut model = Model::new(&[("pool", 1), ("pool/dst", 2), ("pool/dst@s1", 3)], &[]);
    model.guids.insert("pool/dst@s1".into(), 0x11);
    encrypted(&mut model, "pool/dst");
    let mut raw = begin("src/fs@s1", 0x11, 0x10);
    raw.features = StreamFeatures::RAW;
    raw.payload_len = 24;
    let run = prepared(model, &substream(&raw));
    let summary = run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert_eq!(summary.skipped, ["pool/dst@s1"]);
    assert!(run.sent(Ioc::RecvNew).is_empty());
    assert!(state(&run.model).history().is_empty());
    assert_eq!(run.rest(), TAIL);
}

#[test]
fn a_refquota_that_fails_is_reported_only_for_the_last_snapshot_sent() {
    let header = header(None, "s2", vec![fs("src/fs", 0, &[("s1", 0x11), ("s2", 0x12)])]);
    let streams = [
        substream(&begin("src/fs@s1", 0x11, 0)),
        substream(&begin("src/fs@s2", 0x12, 0x11)),
    ];
    let mut model = pool();
    model.unreceived = vec![("refquota".into(), 22), ("compression".into(), 22)];
    let run = prepared(
        model,
        &compound("src/fs@s2", Some(&header), StreamFeatures::empty(), &streams),
    );
    let summary = run.zfs.receive(&run.args("pool/dst")).unwrap();
    let failed: Vec<&str> = summary.property_errors.iter().map(|e| e.property.as_str()).collect();
    assert_eq!(failed, ["compression", "refquota", "compression"]);
    assert!(
        summary
            .property_errors
            .iter()
            .all(|e| e.resource == "pool/dst" && e.errno == Errno::EINVAL)
    );
}

#[test]
fn a_receive_whose_earlier_received_properties_could_not_be_cleared_says_so() {
    let mut model = pool();
    model.error_flags = 1;
    let run = prepared(model, &substream(&begin("src/fs@s1", 0x51, 0)));
    let summary = run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert_eq!(summary.not_cleared, ["pool/dst"]);
    let mut model = pool();
    model.error_flags = 2;
    let run = prepared(model, &substream(&begin("src/fs@s1", 0x51, 0)));
    assert!(run.zfs.receive(&run.args("pool/dst")).unwrap().not_cleared.is_empty());
}

#[test]
fn the_holds_a_stream_carries_are_placed_one_tag_at_a_time_and_its_snapshot_properties_set() {
    let mut top = fs("src/fs", 0, &[("s1", 0x11)]);
    let mut tags = NvList::new();
    tags.push("keep", 1_700_000_000u64).unwrap();
    tags.push("also", 1_700_000_001u64).unwrap();
    let mut holds = NvList::new();
    holds.push("s1", NvValue::Nvlist(tags)).unwrap();
    top.snapholds = Some(holds);
    let mut snapprops = NvList::new();
    snapprops.push_string("user:x", "y").unwrap();
    top.snapprops = vec![("s1".into(), snapprops.clone())];
    let header = header(None, "s1", vec![top]);
    let streams = [substream(&begin("src/fs@s1", 0x11, 0))];
    let run = prepared(
        pool(),
        &compound("src/fs@s1", Some(&header), StreamFeatures::HOLDS, &streams),
    );
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    let held: Vec<Vec<(String, NvValue)>> = run
        .sent(Ioc::Hold)
        .iter()
        .map(|(_, list)| {
            let holds: &NvList = list.lookup("holds").unwrap();
            holds
                .iter()
                .map(|pair| (pair.name_str().unwrap().to_owned(), pair.value().clone()))
                .collect()
        })
        .collect();
    assert_eq!(
        held,
        [
            [("pool/dst@s1".to_owned(), string("keep"))],
            [("pool/dst@s1".to_owned(), string("also"))],
        ]
    );
    let set = run.sent(Ioc::SetProp);
    assert_eq!(set.len(), 1);
    assert_eq!(set[0].0, "pool/dst@s1");
    assert_eq!(set[0].1, snapprops);
    assert_eq!(state(&run.model).set_received, [("pool/dst@s1".to_owned(), true)]);
    let run = prepared(
        pool(),
        &compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &streams),
    );
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert!(run.sent(Ioc::Hold).is_empty());
}

#[test]
fn a_stream_that_cannot_be_received_is_refused_for_what_is_wrong_with_it() {
    let run = prepared(pool(), &end_record(None));
    let got = reason(run.zfs.receive(&run.args("pool/dst")).unwrap_err());
    assert!(
        matches!(got, ReplicationError::BadStream(StreamError::NothingToReceive)),
        "{got:?}"
    );
    let inner = compound("src/fs@s1", None, StreamFeatures::empty(), &[]);
    let run = prepared(pool(), &compound("src/fs@s1", None, StreamFeatures::empty(), &[inner]));
    let got = reason(run.zfs.receive(&run.args("pool/dst")).unwrap_err());
    assert!(
        matches!(got, ReplicationError::BadStream(StreamError::NestedCompound)),
        "{got:?}"
    );
    let streams = [substream(&begin("other/fs@s1", 0x11, 0))];
    let run = prepared(pool(), &compound("src/fs@s1", None, StreamFeatures::empty(), &streams));
    let got = reason(run.zfs.receive(&run.args("pool/dst")).unwrap_err());
    assert!(
        matches!(&got, ReplicationError::BadStream(StreamError::OutsideSent(name)) if name == "other/fs@s1"),
        "{got:?}"
    );
    assert!(run.sent(Ioc::RecvNew).is_empty());
}

#[test]
fn a_new_filesystem_whose_parent_moved_or_an_incremental_one_that_moved_is_found_by_guid() {
    let mut model = Model::new(&[("pool", 1), ("pool/moved", 2), ("pool/moved@s0", 3)], &[]);
    model.guids.insert("pool/moved@s0".into(), 0x10);
    let header = header(None, "s1", vec![fs("src/fs/a", 0x10, &[("s1", 0x21)])]);
    let streams = [substream(&begin("src/fs/a@s1", 0x21, 0))];
    let run = prepared(
        model,
        &compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &streams),
    );
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert_eq!(received_name(&run.sent(Ioc::RecvNew)[0].1), "pool/moved/a@s1");
    let mut model = Model::new(&[("pool", 1), ("pool/moved", 2), ("pool/moved@s1", 3)], &[]);
    model.guids.insert("pool/moved@s1".into(), 0x21);
    let streams = [substream(&begin("src/fs/a@s2", 0x22, 0x21))];
    let run = prepared(model, &compound("src/fs@s2", None, StreamFeatures::empty(), &streams));
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    let recv = run.sent(Ioc::RecvNew);
    assert_eq!(received_name(&recv[0].1), "pool/moved@s2");
    assert_eq!(recv[0].0, "pool/moved");
}

fn replica(names: &[(&str, u64)]) -> Model {
    let mut model = pool();
    for (i, &(name, guid)) in names.iter().enumerate() {
        let txg = 2 * i as u64 + 2;
        model.resources.insert(name.to_owned(), (DMU_OST_ZFS, txg));
        let snapshot = format!("{name}@s1");
        model.resources.insert(snapshot.clone(), (DMU_OST_ZFS, txg + 1));
        model.guids.insert(snapshot, guid);
    }
    model
}

fn moved_header() -> StreamHeader {
    header(
        Some("s1"),
        "s1",
        vec![
            fs("src/fs", 0, &[("s1", 0x10)]),
            fs("src/fs/a", 0x10, &[("s1", 0x20)]),
            fs("src/fs/b", 0x10, &[("s1", 0x30)]),
            fs("src/fs/b/c", 0x30, &[("s1", 0x40)]),
        ],
    )
}

#[test]
fn an_incremental_replication_renames_the_snapshots_the_sender_renamed() {
    let mut model = replica(&[("pool/dst", 0x10)]);
    model.resources.insert("pool/dst@old".into(), (DMU_OST_ZFS, 9));
    model.guids.insert("pool/dst@old".into(), 0x11);
    let header = header(
        Some("s1"),
        "s2",
        vec![fs("src/fs", 0, &[("s1", 0x10), ("new", 0x11), ("s2", 0x12)])],
    );
    let streams = [substream(&begin("src/fs@s2", 0x12, 0x11))];
    let run = prepared(
        model,
        &compound("src/fs@s2", Some(&header), StreamFeatures::empty(), &streams),
    );
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert_eq!(run.renames(), [("pool/dst@old".to_owned(), "pool/dst@new".to_owned())]);
    assert!(run.exists("pool/dst@new") && run.exists("pool/dst@s2"));
}

#[test]
fn a_forced_incremental_replication_destroys_what_the_sender_no_longer_has() {
    let make = || {
        let mut model = replica(&[("pool/dst", 0x10), ("pool/dst/gone", 0x77)]);
        model.resources.insert("pool/dst@gone".into(), (DMU_OST_ZFS, 9));
        model.guids.insert("pool/dst@gone".into(), 0x99);
        model
    };
    let header = header(Some("s1"), "s1", vec![fs("src/fs", 0, &[("s1", 0x10)])]);
    let stream = compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &[]);
    let run = prepared(make(), &stream);
    let mut args = run.args("pool/dst");
    args.force = true;
    run.zfs.receive(&args).unwrap();
    for gone in ["pool/dst@gone", "pool/dst/gone@s1", "pool/dst/gone"] {
        assert!(!run.exists(gone), "{gone}");
    }
    assert!(run.exists("pool/dst@s1"));
    let destroys = run.sent(Ioc::DestroySnaps);
    assert_eq!(destroys.len(), 2);
    assert!(destroys.iter().all(|(_, list)| list.contains("defer")));
    assert_eq!(run.sent(Ioc::Destroy)[0].0, "pool/dst/gone");
    let run = prepared(make(), &stream);
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert!(run.exists("pool/dst@gone") && run.exists("pool/dst/gone"));
}

#[test]
fn a_filesystem_the_sender_moved_is_moved_beneath_its_new_parent() {
    let model = replica(&[
        ("pool/dst", 0x10),
        ("pool/dst/a", 0x20),
        ("pool/dst/a/c", 0x40),
        ("pool/dst/b", 0x30),
    ]);
    let stream = compound("src/fs@s1", Some(&moved_header()), StreamFeatures::empty(), &[]);
    let run = prepared(model, &stream);
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert_eq!(run.renames(), [("pool/dst/a/c".to_owned(), "pool/dst/b/c".to_owned())]);
    assert!(run.exists("pool/dst/b/c@s1"));
}

#[test]
fn a_move_out_of_an_encryption_root_makes_the_filesystem_one_of_its_own_unless_it_is_a_clone() {
    let refused = |clone: bool| {
        let mut model = replica(&[
            ("pool/dst", 0x10),
            ("pool/dst/a", 0x20),
            ("pool/dst/a/c", 0x40),
            ("pool/dst/b", 0x30),
        ]);
        model.failing_for = Some((Ioc::Rename, "pool/dst/a/c".into(), Errno::EACCES));
        if clone {
            model.resources.insert("pool/elsewhere".into(), (DMU_OST_ZFS, 30));
            model.resources.insert("pool/elsewhere@o".into(), (DMU_OST_ZFS, 31));
            model.origins.insert("pool/dst/a/c".into(), "pool/elsewhere@o".into());
        }
        let stream = compound("src/fs@s1", Some(&moved_header()), StreamFeatures::empty(), &[]);
        let run = prepared(model, &stream);
        let _ = run.zfs.receive(&run.args("pool/dst"));
        run.sent(Ioc::ChangeKey)
            .into_iter()
            .map(|(name, list)| (name, list.lookup::<u64>("crypt_cmd").unwrap()))
            .collect::<Vec<_>>()
    };
    let forced = refused(false);
    assert!(!forced.is_empty());
    assert!(
        forced.iter().all(|key| *key == ("pool/dst/a/c".to_owned(), 4)),
        "{forced:?}"
    );
    assert!(refused(true).is_empty());
}

#[test]
fn a_move_that_cannot_be_made_parks_the_filesystem_under_a_temporary_name_and_fails_as_untidy() {
    let mut model = replica(&[
        ("pool/dst", 0x10),
        ("pool/dst/a", 0x20),
        ("pool/dst/a/c", 0x40),
        ("pool/dst/b", 0x30),
    ]);
    model.resources.insert("pool/dst/b/c".into(), (DMU_OST_ZFS, 20));
    let stream = compound("src/fs@s1", Some(&moved_header()), StreamFeatures::empty(), &[]);
    let run = prepared(model, &stream);
    let got = reason(run.zfs.receive(&run.args("pool/dst")).unwrap_err());
    let parked = format!("pool/dst/recv-{}-", std::process::id());
    let ReplicationError::Untidy(names) = got else {
        panic!("{got:?}")
    };
    assert_eq!(names.len(), 1);
    assert!(names[0].starts_with(&parked), "{names:?}");
    let moves = run.renames();
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].0, "pool/dst/a/c");
    assert!(moves[0].1.starts_with(&parked), "{moves:?}");
    assert!(state(&run.model).history().is_empty());
}

#[test]
fn a_clone_the_sender_promoted_is_promoted() {
    let mut model = Model::new(
        &[
            ("pool", 1),
            ("pool/dst", 2),
            ("pool/dst/a", 3),
            ("pool/dst/a@o", 4),
            ("pool/dst/b", 5),
            ("pool/dst/b@b1", 6),
            ("pool/dst@s1", 7),
        ],
        &[],
    );
    for (name, guid) in [("pool/dst@s1", 0x10), ("pool/dst/a@o", 0xa0), ("pool/dst/b@b1", 0xb1)] {
        model.guids.insert(name.into(), guid);
    }
    model.origins.insert("pool/dst/b".into(), "pool/dst/a@o".into());
    let mut a = fs("src/fs/a", 0x10, &[]);
    a.origin = Some(0xa0);
    let b = fs("src/fs/b", 0x10, &[("o", 0xa0), ("b1", 0xb1)]);
    let header = header(Some("s1"), "s1", vec![fs("src/fs", 0, &[("s1", 0x10)]), a, b]);
    let stream = compound("src/fs@s1", Some(&header), StreamFeatures::empty(), &[]);
    let run = prepared(model, &stream);
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    let promoted: Vec<String> = run.sent(Ioc::Promote).into_iter().map(|(name, _)| name).collect();
    assert_eq!(promoted, ["pool/dst/b"]);
    assert!(run.exists("pool/dst/b@o") && !run.exists("pool/dst/a@o"));
}

#[test]
fn a_raw_compound_stream_makes_the_encryption_roots_the_header_marks_and_no_others() {
    let mut top = fs("src/fs", 0, &[("s1", 0x11)]);
    top.encryption_root = true;
    let mut sent = NvList::new();
    sent.push_string("keylocation", "file:///k").unwrap();
    top.props = Some(sent);
    let mut own = fs("src/fs/own", 0x11, &[("s1", 0x31)]);
    own.encryption_root = true;
    let mut sent = NvList::new();
    sent.push_string("keylocation", "file:///o").unwrap();
    own.props = Some(sent);
    let mut header = header(None, "s1", vec![top, fs("src/fs/child", 0x11, &[("s1", 0x21)]), own]);
    header.raw = true;
    let mut streams = Vec::new();
    for (name, guid) in [("src/fs@s1", 0x11), ("src/fs/child@s1", 0x21), ("src/fs/own@s1", 0x31)] {
        let mut raw = begin(name, guid, 0);
        raw.features = StreamFeatures::RAW;
        raw.payload_len = 16;
        streams.push(substream(&raw));
    }
    let mut model = pool();
    for (name, root, location) in [
        ("pool/dst", "pool", Some("none")),
        ("pool/dst/child", "pool/dst/child", None),
        ("pool/dst/own", "pool/dst/own", Some("file:///o")),
    ] {
        encrypted(&mut model, name);
        let props = model.props.get_mut(name).unwrap();
        props
            .push("encryptionroot", prop_entry(string(root), Some("-")))
            .unwrap();
        if let Some(location) = location {
            props
                .push("keylocation", prop_entry(string(location), Some("-")))
                .unwrap();
        }
    }
    let run = prepared(
        model,
        &compound("src/fs@s1", Some(&header), StreamFeatures::RAW, &streams),
    );
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    let keys: Vec<(String, u64)> = run
        .sent(Ioc::ChangeKey)
        .into_iter()
        .map(|(name, list)| (name, list.lookup::<u64>("crypt_cmd").unwrap()))
        .collect();
    assert_eq!(keys, [("pool/dst".to_owned(), 4), ("pool/dst/child".to_owned(), 5)]);
    let set = run.sent(Ioc::SetProp);
    assert_eq!(set.len(), 1);
    assert_eq!(set[0].0, "pool/dst");
    assert_eq!(set[0].1.lookup::<&str>("keylocation").unwrap(), "file:///k");
    assert_eq!(state(&run.model).set_received, [("pool/dst".to_owned(), false)]);
}

#[test]
fn the_top_of_a_raw_compound_stream_keeps_a_key_of_its_own_that_the_header_does_not_mark() {
    let mut header = header(None, "s1", vec![fs("src/fs", 0, &[("s1", 0x11)])]);
    header.raw = true;
    let mut raw = begin("src/fs@s1", 0x11, 0);
    raw.features = StreamFeatures::RAW;
    raw.payload_len = 16;
    let mut model = pool();
    encrypted(&mut model, "pool/dst");
    let props = model.props.get_mut("pool/dst").unwrap();
    props
        .push("encryptionroot", prop_entry(string("pool/dst"), Some("-")))
        .unwrap();
    let streams = [substream(&raw)];
    let run = prepared(
        model,
        &compound("src/fs@s1", Some(&header), StreamFeatures::RAW, &streams),
    );
    run.zfs.receive(&run.args("pool/dst")).unwrap();
    assert!(run.sent(Ioc::ChangeKey).is_empty());
}

#[test]
fn an_abort_destroys_the_hidden_partial_receive_or_an_inconsistent_target_and_nothing_else() {
    let mut model = Model::new(&[("pool", 1), ("pool/dst", 2), ("pool/dst/%recv", 3)], &[]);
    model.inconsistent.insert("pool/dst/%recv".into());
    let (zfs, model) = kernel(model);
    zfs.abort_resumable_receive("pool/dst").unwrap();
    let destroyed: Vec<String> = state(&model).changes().into_iter().map(|(_, name, _)| name).collect();
    assert_eq!(destroyed, ["pool/dst/%recv"]);
    assert_eq!(state(&model).history(), ["p: zfs receive -A pool/dst"]);
    let partial = |inconsistent: bool| {
        let mut model = Model::new(&[("pool", 1), ("pool/dst", 2)], &[]);
        if inconsistent {
            model.inconsistent.insert("pool/dst".into());
        }
        let mut props = NvList::new();
        props
            .push("receive_resume_token", prop_entry(string("1-abc"), Some("-")))
            .unwrap();
        props
            .push("mountpoint", prop_entry(string("none"), Some("pool/dst")))
            .unwrap();
        model.props.insert("pool/dst".into(), props);
        kernel(model)
    };
    let (zfs, model) = partial(true);
    zfs.abort_resumable_receive("pool/dst").unwrap();
    assert!(!state(&model).resources.contains_key("pool/dst"));
    let (zfs, model) = partial(false);
    let got = reason(zfs.abort_resumable_receive("pool/dst").unwrap_err());
    assert!(matches!(got, ReplicationError::NoResumableState(name) if name == "pool/dst"));
    assert!(state(&model).changes().is_empty());
}

#[test]
fn the_receive_arguments_refuse_properties_the_stream_or_the_other_arguments_give() {
    let (reader, _writer) = std::io::pipe().unwrap();
    let mut args = ReceiveArgs::new("pool/dst", reader.as_fd());
    let set = |args: &mut ReceiveArgs<'_>, name: &str, value: &str| refusal(args.set(name, value).unwrap_err()).1;
    assert_eq!(set(&mut args, "origin", "pool/a@b"), PropertyRefusal::GivenByArgs);
    assert_eq!(set(&mut args, "keyformat", "raw"), PropertyRefusal::GivenByArgs);
    assert_eq!(set(&mut args, "pbkdf2iters", "100000"), PropertyRefusal::GivenByArgs);
    assert_eq!(set(&mut args, "volsize", "1G"), PropertyRefusal::FromStream);
    assert_eq!(set(&mut args, "version", "5"), PropertyRefusal::FromStream);
    assert_eq!(set(&mut args, "normalization", "formD"), PropertyRefusal::CreationOnly);
    assert_eq!(set(&mut args, "used", "1"), PropertyRefusal::Readonly);
    assert!(matches!(
        set(&mut args, "refreservation", "auto"),
        PropertyRefusal::BadValue(_)
    ));
    assert_eq!(set(&mut args, "nonsense", "1"), PropertyRefusal::Unknown);
    let exclude = |args: &mut ReceiveArgs<'_>, name: &str| refusal(args.exclude(name).unwrap_err()).1;
    assert_eq!(exclude(&mut args, "origin"), PropertyRefusal::GivenByArgs);
    assert_eq!(exclude(&mut args, "version"), PropertyRefusal::FromStream);
    assert_eq!(exclude(&mut args, "volsize"), PropertyRefusal::FromStream);
    assert_eq!(exclude(&mut args, "casesensitivity"), PropertyRefusal::CreationOnly);
    assert_eq!(exclude(&mut args, "used"), PropertyRefusal::Readonly);
    assert_eq!(exclude(&mut args, "nonsense"), PropertyRefusal::Unknown);
    for allowed in ["encryption", "keyformat", "pbkdf2iters", "user:x"] {
        args.exclude(allowed).unwrap();
    }
    args.set("user:x", "y").unwrap();
    assert!(!args.excluded.iter().any(|name| name == "user:x"));
    args.exclude("user:x").unwrap();
    assert!(args.changes.is_empty());
}
