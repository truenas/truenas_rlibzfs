// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::io::Read;
use std::os::fd::{AsFd, AsRawFd};
use std::process::{Command, Stdio};

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::{Errno, Error, REPLAY_RECORD_LEN, RecvArgs, SendArgs, SendFlags, SendSpaceArgs};

use common::{Live, Tree, as_root, filesystem, get, live, run, snapshot, soon};

fn filesystem_with_data(live: &Live, name: &str, mib: usize) {
    filesystem(live, name);
    run("zfs", &["mount", name]);
    let mountpoint = get(name, "mountpoint").remove(0);
    run(
        "sh",
        &["-c", &format!("head -c {mib}M /dev/urandom > '{mountpoint}/data'")],
    );
}

fn ours(live: &Live, snapshot: &str, from: Option<&str>, flags: SendFlags) -> Vec<u8> {
    let (mut reader, writer) = std::io::pipe().unwrap();
    let drain = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).unwrap();
        bytes
    });
    live.dev
        .send(&SendArgs {
            snapshot,
            from,
            fd: writer.as_fd(),
            flags,
            resume: None,
            redaction_bookmark: None,
        })
        .unwrap();
    drop(writer);
    drain.join().unwrap()
}

fn cli(args: &[&str]) -> Vec<u8> {
    let out = Command::new("zfs").arg("send").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "zfs send {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn cli_estimate(args: &[&str]) -> u64 {
    let out = String::from_utf8(cli(&[&["-nP"], args].concat())).unwrap();
    let line = out.lines().find_map(|line| line.strip_prefix("size\t")).unwrap();
    line.parse().unwrap()
}

#[test]
fn a_stream_sent_here_is_byte_for_byte_the_stream_zfs_send_writes() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "send");
    filesystem_with_data(&live, &tree.0, 2);
    let (a, b) = (tree.at("@a"), tree.at("@b"));
    snapshot(&live, &[&a]);
    run(
        "sh",
        &[
            "-c",
            &format!("head -c 1M /dev/urandom >> '{}/data'", get(&tree.0, "mountpoint")[0]),
        ],
    );
    snapshot(&live, &[&b]);
    assert_eq!(ours(&live, &a, None, SendFlags::empty()), cli(&[&a]));
    let flags = SendFlags::LARGE_BLOCK | SendFlags::EMBED_DATA | SendFlags::COMPRESS;
    assert_eq!(ours(&live, &b, Some(&a), flags), cli(&["-L", "-e", "-c", "-i", &a, &b]));
}

#[test]
fn an_estimate_made_here_is_the_size_zfs_send_estimates() {
    let Some(live) = live() else { return };
    let (s1, s3) = (format!("{}/space@s1", live.pool), format!("{}/space@s3", live.pool));
    let estimate = |from: Option<&str>, flags| {
        live.dev
            .send_space(&SendSpaceArgs {
                snapshot: &s3,
                from,
                flags,
                ..SendSpaceArgs::default()
            })
            .unwrap()
    };
    assert_eq!(estimate(None, SendFlags::empty()), cli_estimate(&[&s3]));
    assert_eq!(
        estimate(Some(&s1), SendFlags::COMPRESS | SendFlags::LARGE_BLOCK),
        cli_estimate(&["-c", "-L", "-i", &s1, &s3])
    );
}

#[test]
fn a_stream_zfs_send_wrote_received_here_makes_its_snapshot_with_the_received_properties() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "recv");
    filesystem(&live, &tree.0);
    filesystem_with_data(&live, &tree.at("/source"), 1);
    let source = tree.at("/source@a");
    snapshot(&live, &[&source]);
    let receive = |snapshot: &str, props: Option<&NvList>| {
        let mut child = Command::new("zfs")
            .args(["send", &source])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let mut begin = [0; REPLAY_RECORD_LEN];
        stdout.read_exact(&mut begin).unwrap();
        let got = live.dev.receive(&RecvArgs {
            name: &tree.0,
            snapshot,
            begin_record: &begin,
            fd: stdout.as_fd(),
            props,
            local_props: None,
            origin: None,
            force: false,
            heal: false,
            resumable: false,
            key: None,
        });
        drop(stdout);
        let _ = child.wait();
        got
    };
    let mut props = NvList::new();
    props.push_string("user:sent", "here").unwrap();
    let copy = tree.at("/copy@a");
    let got = receive(&copy, Some(&props)).unwrap();
    assert_eq!((got.error_flags, got.failed_props), (0, Vec::new()));
    assert!(got.read_bytes > 0);
    assert_eq!(get(&copy, "guid"), get(&source, "guid"));
    assert_eq!(
        run(
            "zfs",
            &["get", "-H", "-o", "value,source", "user:sent", &tree.at("/copy")]
        )
        .trim(),
        "here\treceived"
    );
    let again = receive(&tree.at("/copy@again"), None).unwrap_err();
    assert_eq!(again.errno(), Some(Errno::EEXIST), "{again:?}");
}

#[test]
fn a_send_under_way_reports_its_progress_to_this_process_and_none_once_done() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "progress");
    filesystem_with_data(&live, &tree.0, 8);
    let a = tree.at("@a");
    snapshot(&live, &[&a]);
    let (mut reader, writer) = std::io::pipe().unwrap();
    let seen = std::thread::scope(|scope| {
        let send = scope.spawn(|| {
            live.dev.send(&SendArgs {
                snapshot: &a,
                from: None,
                fd: writer.as_fd(),
                flags: SendFlags::empty(),
                resume: None,
                redaction_bookmark: None,
            })
        });
        let seen = std::cell::Cell::new(None);
        assert!(soon(|| {
            seen.set(
                live.dev
                    .send_progress(&a, writer.as_raw_fd())
                    .ok()
                    .filter(|p| p.bytes > 0),
            );
            seen.get().is_some()
        }));
        let drain = std::thread::spawn(move || {
            let mut stream = Vec::new();
            reader.read_to_end(&mut stream).unwrap();
            stream.len()
        });
        send.join().unwrap().unwrap();
        (seen.get().unwrap(), drain)
    });
    let (seen, drain) = seen;
    let done = live.dev.send_progress(&a, writer.as_raw_fd()).unwrap_err();
    assert!(
        matches!(
            done,
            Error::Failed {
                errno: Errno::ENOENT,
                ..
            }
        ),
        "{done:?}"
    );
    drop(writer);
    let total = drain.join().unwrap();
    assert!(seen.bytes <= total as u64, "{seen:?} of {total}");
}
