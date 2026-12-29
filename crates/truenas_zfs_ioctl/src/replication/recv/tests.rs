// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::{AsFd, AsRawFd};
use std::sync::{Arc, Mutex};

use super::*;
use crate::testing::{
    abi_decl, abi_decls, assert_fits_kernel_table, fake, in_secret_memory, name, put_nvlist, secret_memory, zfs_source,
};

type Sent = Arc<Mutex<Vec<(String, NvList, bool)>>>;

fn kernel(out: NvList) -> (ZfsDevice, Sent) {
    let sent = Sent::default();
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, src, dst| {
        assert_eq!(ioc, Ioc::RecvNew);
        let secret = in_secret_memory(src.as_ptr() as usize);
        seen.lock()
            .unwrap()
            .push((name(cmd), NvList::unpack(src).unwrap(), secret));
        put_nvlist(cmd, dst, &out)
    });
    (dev, sent)
}

fn outcome(errors: &[(&str, i32)]) -> NvList {
    let mut failed = NvList::new();
    for &(name, errno) in errors {
        failed.push(name, errno).unwrap();
    }
    let mut out = NvList::new();
    out.push("read_bytes", 1u64 << 32).unwrap();
    out.push("error_flags", 2u64).unwrap();
    out.push("errors", NvValue::Nvlist(failed)).unwrap();
    out
}

fn record() -> [u8; REPLAY_RECORD_LEN] {
    std::array::from_fn(|i| i as u8)
}

#[test]
fn a_receive_names_the_existing_filesystem_and_sends_the_snapshot_record_and_options_under_the_names_it_reads() {
    let (dev, sent) = kernel(outcome(&[("mountpoint", 22), ("user:x", 1)]));
    let (reader, _writer) = std::io::pipe().unwrap();
    let mut props = NvList::new();
    props.push("compression", 15u64).unwrap();
    let mut local = NvList::new();
    local.push("readonly", 1u64).unwrap();
    local.push("mountpoint", NvValue::Boolean).unwrap();
    let begin = record();
    let got = dev
        .receive(&RecvArgs {
            name: "tank/dst",
            snapshot: "tank/dst/new@a",
            begin_record: &begin,
            fd: reader.as_fd(),
            props: Some(&props),
            local_props: Some(&local),
            origin: Some("tank/dst/origin@o"),
            force: true,
            heal: true,
            resumable: false,
            key: None,
        })
        .unwrap();
    assert_eq!(
        got,
        RecvOutcome {
            read_bytes: 1 << 32,
            error_flags: 2,
            failed_props: vec![
                ("mountpoint".to_owned(), Errno::EINVAL),
                ("user:x".to_owned(), Errno::EPERM)
            ],
        }
    );
    dev.receive(&RecvArgs {
        name: "tank/dst",
        snapshot: "tank/dst@b",
        begin_record: &begin,
        fd: reader.as_fd(),
        props: None,
        local_props: None,
        origin: None,
        force: false,
        heal: false,
        resumable: false,
        key: None,
    })
    .unwrap();
    let sent = sent.lock().unwrap();
    let input = NvValue::Int32(reader.as_raw_fd());
    let mut full = NvList::new();
    full.push_string("snapname", "tank/dst/new@a").unwrap();
    full.push("props", NvValue::Nvlist(props)).unwrap();
    full.push("localprops", NvValue::Nvlist(local)).unwrap();
    full.push_string("origin", "tank/dst/origin@o").unwrap();
    full.push("begin_record", NvValue::ByteArray(begin.to_vec())).unwrap();
    full.push("input_fd", input.clone()).unwrap();
    for flag in ["force", "heal"] {
        full.push(flag, NvValue::Boolean).unwrap();
    }
    let mut bare = NvList::new();
    bare.push_string("snapname", "tank/dst@b").unwrap();
    bare.push("begin_record", NvValue::ByteArray(begin.to_vec())).unwrap();
    bare.push("input_fd", input).unwrap();
    let ours: Vec<(&str, &NvList)> = sent.iter().map(|(name, list, _)| (name.as_str(), list)).collect();
    assert_eq!(ours, [("tank/dst", &full), ("tank/dst", &bare)]);
    for (_, list) in ours {
        assert_fits_kernel_table(Ioc::RecvNew, list);
    }
}

#[test]
fn a_receive_whose_reply_lacks_its_property_errors_is_a_bad_reply_not_a_clean_receive() {
    let mut out = outcome(&[]);
    out.remove("errors");
    let (dev, _) = kernel(out);
    let (reader, _writer) = std::io::pipe().unwrap();
    let err = dev
        .receive(&RecvArgs {
            name: "tank",
            snapshot: "tank/new@a",
            begin_record: &record(),
            fd: reader.as_fd(),
            props: None,
            local_props: None,
            origin: None,
            force: false,
            heal: false,
            resumable: false,
            key: None,
        })
        .unwrap_err();
    assert!(matches!(err, Error::BadReply { ioc: Ioc::RecvNew, .. }), "{err:?}");
}

#[test]
fn the_key_of_a_receive_goes_last_under_hidden_args_and_only_from_secret_memory() {
    if !secret_memory() {
        return;
    }
    let (dev, sent) = kernel(outcome(&[]));
    let (reader, _writer) = std::io::pipe().unwrap();
    let mut key = WrappingKey::zeroed().unwrap();
    key.as_mut_bytes().fill(0x5a);
    dev.receive(&RecvArgs {
        name: "tank",
        snapshot: "tank/enc@a",
        begin_record: &record(),
        fd: reader.as_fd(),
        props: None,
        local_props: None,
        origin: None,
        force: false,
        heal: false,
        resumable: true,
        key: Some(&key),
    })
    .unwrap();
    let (_, list, secret) = sent.lock().unwrap().pop().unwrap();
    let names: Vec<&str> = list.iter().filter_map(|pair| pair.name_str()).collect();
    assert_eq!(
        names,
        ["snapname", "begin_record", "input_fd", "resumable", "hidden_args"]
    );
    let hidden: &NvList = list.lookup("hidden_args").unwrap();
    assert_eq!(hidden.get("wkeydata"), Some(&NvValue::Uint8Array(vec![0x5a; 32])));
    assert!(secret);
}

#[test]
fn the_begin_record_is_as_long_as_the_replay_record_of_the_zfs_tree() {
    let Some(abi) = zfs_source("lib/libzfs_core/libzfs_core.abi") else {
        return;
    };
    let decls = abi_decls(&abi);
    assert_eq!(
        abi_decl(&decls, "<class-decl name='dmu_replay_record' ").bits,
        REPLAY_RECORD_LEN * 8
    );
}
