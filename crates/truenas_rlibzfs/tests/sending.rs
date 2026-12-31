// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use common::{
    Live, Scratch, as_root, as_user, create_filesystem, create_snapshot_tree, create_volume, fill, live, polled,
    receive_by_cli, resume_token, run, zfs_send,
};
use truenas_rlibzfs::{
    CloneSnapshotArgs, DestroyResourceArgs, DestroySnapshotsArgs, Errno, Error, RenameSnapshotArgs, ReplicationError,
    ResumeSendArgs, ResumeStream, ResumeToken, SendArgs, SendProgress, SendStream, Snapshots, Zfs,
};

fn cli_estimate(args: &[&str]) -> u64 {
    let out = run("zfs", &[&["send", "-nP"][..], args].concat());
    let size = out.lines().filter_map(|line| line.strip_prefix("size\t")).next_back();
    size.unwrap_or_else(|| panic!("{out}")).parse().unwrap()
}

fn ours(zfs: &Zfs, stream: SendStream<'_>, progress: Option<&SendProgress>) -> Result<Vec<u8>, Error> {
    let (mut reader, writer) = std::io::pipe().unwrap();
    std::thread::scope(|scope| {
        let read = scope.spawn(move || {
            let mut out = Vec::new();
            reader.read_to_end(&mut out).unwrap();
            out
        });
        let sent = zfs.send(&SendArgs {
            stream,
            output: writer.as_fd(),
            progress,
        });
        drop(writer);
        let out = read.join().unwrap();
        sent.map(|()| out)
    })
}

fn assert_same(what: &str, ours: &[u8], cli: &[u8]) {
    if ours != cli {
        let at = ours
            .iter()
            .zip(cli)
            .position(|(a, b)| a != b)
            .unwrap_or(ours.len().min(cli.len()));
        panic!(
            "{what}: {} bytes here and {} from zfs send, first differing at {at}",
            ours.len(),
            cli.len()
        );
    }
}

fn tree(live: &Live) -> Scratch {
    let top = Scratch::create(live, "send", &["compression=lz4", "user:x=one"]);
    let fs = top.0.as_str();
    let child = format!("{fs}/child");
    create_filesystem(live, &child, &["atime=off"], true);
    create_volume(live, &format!("{fs}/vol"), 4 << 20);
    fill(fs, "a", 1 << 20, 1);
    fill(&child, "a", 512 << 10, 2);
    create_snapshot_tree(live, fs, "s1", &[]);
    let mid = format!("{fs}/mid");
    create_filesystem(live, &mid, &[], true);
    fill(&mid, "a", 256 << 10, 3);
    fill(fs, "b", 1 << 20, 4);
    fill(&child, "b", 512 << 10, 5);
    create_snapshot_tree(live, fs, "s2", &[("user:snap", "two")]);
    let clone = format!("{fs}/clone");
    let origin = format!("{child}@s1");
    let mut args = CloneSnapshotArgs::new(&origin, &clone);
    args.mount = true;
    live.zfs.clone_snapshot(&args).unwrap();
    fill(&clone, "c", 256 << 10, 6);
    fill(fs, "c", 1 << 20, 7);
    create_snapshot_tree(live, fs, "s3", &[]);
    create_filesystem(live, &format!("{fs}/late"), &[], false);
    top
}

#[test]
fn each_stream_sent_here_is_byte_for_byte_the_one_zfs_send_writes_with_the_same_estimate() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let top = tree(&live);
    let fs = top.0.as_str();
    let snap = |name: &str| format!("{fs}@{name}");
    let (s1, s2, s3) = (snap("s1"), snap("s2"), snap("s3"));
    let child_s1 = format!("{fs}/child@s1");
    let clone_s3 = format!("{fs}/clone@s3");
    let vol_s2 = format!("{fs}/vol@s2");
    let recv = format!("{}/recv@first", live.pool);
    let base = SendStream::default();
    let cases: Vec<(Vec<&str>, SendStream<'_>)> = vec![
        (vec![&s1], SendStream { snapshot: &s1, ..base }),
        (
            vec!["-i", "@s1", &s2],
            SendStream {
                snapshot: &s2,
                from_name: Some("@s1"),
                ..base
            },
        ),
        (
            vec!["-i", &s1, &s3],
            SendStream {
                snapshot: &s3,
                from_name: Some(&s1),
                ..base
            },
        ),
        (
            vec!["-I", "@s1", &s3],
            SendStream {
                snapshot: &s3,
                from_name: Some("@s1"),
                intermediates: true,
                ..base
            },
        ),
        (
            vec!["-p", &s2],
            SendStream {
                snapshot: &s2,
                properties: true,
                ..base
            },
        ),
        (
            vec!["-p", "-i", "@s1", &s2],
            SendStream {
                snapshot: &s2,
                from_name: Some("@s1"),
                properties: true,
                ..base
            },
        ),
        (
            vec!["-p", "-I", "@s1", &s3],
            SendStream {
                snapshot: &s3,
                from_name: Some("@s1"),
                intermediates: true,
                properties: true,
                ..base
            },
        ),
        (
            vec!["-R", &s3],
            SendStream {
                snapshot: &s3,
                replicate: true,
                ..base
            },
        ),
        (
            vec!["-R", &s1],
            SendStream {
                snapshot: &s1,
                replicate: true,
                ..base
            },
        ),
        (
            vec!["-R", "-i", "@s1", &s3],
            SendStream {
                snapshot: &s3,
                from_name: Some("@s1"),
                replicate: true,
                ..base
            },
        ),
        (
            vec!["-R", "-I", "@s1", &s3],
            SendStream {
                snapshot: &s3,
                from_name: Some("@s1"),
                intermediates: true,
                replicate: true,
                ..base
            },
        ),
        (
            vec!["-L", "-c", "-e", &s2],
            SendStream {
                snapshot: &s2,
                large_blocks: true,
                compressed: true,
                embed_data: true,
                ..base
            },
        ),
        (
            vec!["-R", "-L", "-c", "-e", "-i", "@s2", &s3],
            SendStream {
                snapshot: &s3,
                from_name: Some("@s2"),
                replicate: true,
                large_blocks: true,
                compressed: true,
                embed_data: true,
                ..base
            },
        ),
        (
            vec!["-i", &child_s1, &clone_s3],
            SendStream {
                snapshot: &clone_s3,
                from_name: Some(&child_s1),
                ..base
            },
        ),
        (
            vec!["-I", &child_s1, &clone_s3],
            SendStream {
                snapshot: &clone_s3,
                from_name: Some(&child_s1),
                intermediates: true,
                ..base
            },
        ),
        (
            vec!["-R", &clone_s3],
            SendStream {
                snapshot: &clone_s3,
                replicate: true,
                ..base
            },
        ),
        (
            vec!["-i", "@s1", &vol_s2],
            SendStream {
                snapshot: &vol_s2,
                from_name: Some("@s1"),
                ..base
            },
        ),
        (
            vec!["-p", &recv],
            SendStream {
                snapshot: &recv,
                properties: true,
                ..base
            },
        ),
    ];
    for (args, stream) in cases {
        let what = format!("zfs send {}", args.join(" "));
        let ours = ours(&live.zfs, stream, None).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_same(&what, &ours, &zfs_send(&args));
        let estimate = live.zfs.estimate_send_size(&stream).unwrap();
        assert_eq!(estimate, cli_estimate(&args), "{what}");
    }
}

#[test]
fn an_encrypted_tree_is_sent_raw_as_zfs_send_w_sends_it_and_not_at_all_with_its_properties_otherwise() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let location = format!("keylocation=file:///var/tmp/{}/key", live.pool);
    let top = Scratch::create_by_cli(&live, "send-enc", &["encryption=on", "keyformat=passphrase", &location]);
    let fs = top.0.as_str();
    let child = format!("{fs}/c");
    create_filesystem(&live, &child, &[], true);
    fill(fs, "a", 512 << 10, 8);
    create_snapshot_tree(&live, fs, "s1", &[]);
    fill(&child, "b", 512 << 10, 9);
    create_snapshot_tree(&live, fs, "s2", &[]);
    let (s1, s2) = (format!("{fs}@s1"), format!("{fs}@s2"));
    let raw = SendStream {
        raw: true,
        ..SendStream::default()
    };
    for (args, stream) in [
        (vec!["-w", &s1], SendStream { snapshot: &s1, ..raw }),
        (
            vec!["-w", "-i", "@s1", &s2],
            SendStream {
                snapshot: &s2,
                from_name: Some("@s1"),
                ..raw
            },
        ),
        (
            vec!["-w", "-R", &s2],
            SendStream {
                snapshot: &s2,
                replicate: true,
                ..raw
            },
        ),
        (
            vec!["-w", "-R", "-I", "@s1", &s2],
            SendStream {
                snapshot: &s2,
                from_name: Some("@s1"),
                intermediates: true,
                replicate: true,
                ..raw
            },
        ),
        (
            vec![&s2],
            SendStream {
                snapshot: &s2,
                ..SendStream::default()
            },
        ),
    ] {
        let what = format!("zfs send {}", args.join(" "));
        let ours = ours(&live.zfs, stream, None).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_same(&what, &ours, &zfs_send(&args));
    }
    let replicate = SendStream {
        snapshot: &s2,
        replicate: true,
        ..SendStream::default()
    };
    let refused = ours(&live.zfs, replicate, None).unwrap_err();
    assert!(
        matches!(&refused, Error::Replication { reason: ReplicationError::NeedsRaw(name), .. } if name == fs),
        "{refused:?}"
    );
    assert!(
        !Command::new("zfs")
            .args(["send", "-R", &s2])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn progress_names_each_snapshot_as_it_is_sent_with_its_bytes_so_far_and_the_estimate() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let top = Scratch::create(&live, "send-progress", &["compression=off"]);
    let fs = top.0.as_str();
    create_snapshot_tree(&live, fs, "s1", &[]);
    fill(fs, "a", 8 << 20, 10);
    create_snapshot_tree(&live, fs, "s2", &[]);
    fill(fs, "b", 8 << 20, 11);
    create_snapshot_tree(&live, fs, "s3", &[]);
    let stream = SendStream {
        snapshot: &format!("{fs}@s3"),
        from_name: Some("@s1"),
        intermediates: true,
        ..SendStream::default()
    };
    let progress = SendProgress::new();
    let (total, seen) = polled(&live.zfs, &progress, || {
        let (mut reader, writer) = std::io::pipe().unwrap();
        std::thread::scope(|scope| {
            let read = scope.spawn(move || {
                let mut total = 0;
                let mut buf = vec![0; 64 << 10];
                loop {
                    match reader.read(&mut buf).unwrap() {
                        0 => return total,
                        n => total += n,
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            live.zfs
                .send(&SendArgs {
                    stream,
                    output: writer.as_fd(),
                    progress: Some(&progress),
                })
                .unwrap();
            drop(writer);
            read.join().unwrap()
        })
    });
    assert!(progress.status(&live.zfs).unwrap().is_none());
    let named: Vec<(String, Option<String>, usize, usize)> = seen
        .iter()
        .map(|s| (s.snapshot.clone(), s.from_name.clone(), s.stream_index, s.stream_count))
        .collect();
    let mut kinds = named.clone();
    kinds.dedup();
    assert_eq!(
        kinds,
        [
            (format!("{fs}@s2"), Some(format!("{fs}@s1")), 0, 2),
            (format!("{fs}@s3"), Some(format!("{fs}@s2")), 1, 2),
        ],
        "{seen:?}"
    );
    for pair in seen.windows(2) {
        if pair[0].stream_index == pair[1].stream_index {
            assert!(
                pair[0].bytes <= pair[1].bytes && pair[0].blocks <= pair[1].blocks,
                "{pair:?}"
            );
        }
    }
    let estimate = seen[0].estimate.unwrap();
    assert!(estimate > 8 << 20 && estimate < 9 << 20, "{estimate}");
    assert!(seen.iter().all(|s| s.bytes <= total as u64), "{total}");
}

#[test]
fn a_user_without_permission_to_send_is_refused_with_eperm_but_may_estimate() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let first = format!("{}/fs@first", live.pool);
    let tree = format!("{}/props@snap", live.pool);
    for stream in [
        SendStream {
            snapshot: &first,
            ..SendStream::default()
        },
        SendStream {
            snapshot: &tree,
            replicate: true,
            ..SendStream::default()
        },
    ] {
        let e = ours(&live.zfs, stream, None).unwrap_err();
        assert_eq!(e.errno(), Some(Errno::EPERM), "{e:?}");
        assert!(live.zfs.estimate_send_size(&stream).unwrap() > 0);
    }
}

#[test]
fn a_stream_sent_to_a_file_or_to_dev_null_is_copied_from_a_pipe_of_the_call_s_own() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let top = Scratch::create(&live, "send-file", &[]);
    let fs = top.0.as_str();
    fill(fs, "a", 1 << 20, 12);
    create_snapshot_tree(&live, fs, "s1", &[]);
    let s1 = format!("{fs}@s1");
    let stream = SendStream {
        snapshot: &s1,
        properties: true,
        ..SendStream::default()
    };
    let send = |output: &std::fs::File| {
        live.zfs.send(&SendArgs {
            stream,
            output: output.as_fd(),
            progress: None,
        })
    };
    let path = PathBuf::from(format!("/var/tmp/{}/send-file.stream", live.pool));
    let file = std::fs::File::create(&path).unwrap();
    send(&file).unwrap();
    drop(file);
    let written = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_same("zfs send -p to a file", &written, &zfs_send(&["-p", &s1]));
    send(&std::fs::OpenOptions::new().write(true).open("/dev/null").unwrap()).unwrap();
    let e = send(&std::fs::File::open("/dev/null").unwrap()).unwrap_err();
    assert_eq!(e.errno(), Some(Errno::EBADF), "{e:?}");
}

fn broken_off(target: &str, stream: &[u8]) -> String {
    receive_by_cli(&["-s", "-u", target], &stream[..stream.len() / 2]).unwrap_err();
    let token = resume_token(target);
    assert_ne!(token, "-", "{target}");
    token
}

fn cli_token(token: &str) -> BTreeMap<String, String> {
    let out = run("zfs", &["send", "-nvt", token]);
    out.lines()
        .filter_map(|line| line.strip_prefix('\t')?.split_once(" = "))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

fn our_token(token: &str) -> BTreeMap<String, String> {
    let token = ResumeToken::decode(token).unwrap();
    let mut fields: BTreeMap<String, String> = [
        ("toname", token.to_name.clone()),
        ("toguid", format!("{:#x}", token.to_guid)),
        ("object", format!("{:#x}", token.object)),
        ("offset", format!("{:#x}", token.offset)),
        ("bytes", format!("{:#x}", token.bytes)),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect();
    if let Some(from) = token.from_guid {
        fields.insert("fromguid".to_owned(), format!("{from:#x}"));
    }
    for (flag, set) in [
        ("largeblockok", token.large_blocks),
        ("embedok", token.embed_data),
        ("compressok", token.compressed),
        ("rawok", token.raw),
    ] {
        if set {
            fields.insert(flag.to_owned(), "1".to_owned());
        }
    }
    fields
}

fn resumed(send: impl FnOnce(std::os::fd::BorrowedFd<'_>) -> Result<(), Error>) -> Result<Vec<u8>, Error> {
    let (mut reader, writer) = std::io::pipe().unwrap();
    std::thread::scope(|scope| {
        let read = scope.spawn(move || {
            let mut out = Vec::new();
            reader.read_to_end(&mut out).unwrap();
            out
        });
        let sent = send(writer.as_fd());
        drop(writer);
        let out = read.join().unwrap();
        sent.map(|()| out)
    })
}

fn cli_refusal(args: &[&str]) -> String {
    let out = Command::new("zfs").arg("send").args(args).output().unwrap();
    assert!(!out.status.success(), "zfs send {args:?} did not fail");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_send_resumed_from_a_token_is_the_one_zfs_send_t_writes_and_finds_its_snapshots_as_it_does() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let src = Scratch::create(&live, "resume-src", &["compression=off"]);
    let fs = src.0.as_str();
    fill(fs, "a", 2 << 20, 21);
    create_snapshot_tree(&live, fs, "s1", &[]);
    fill(fs, "b", 2 << 20, 22);
    create_snapshot_tree(&live, fs, "s2", &[]);
    let dst = Scratch::create(&live, "resume-dst", &[]);
    let (s1, s2) = (format!("{fs}@s1"), format!("{fs}@s2"));
    let resume = |token: &str, embed_data: bool| {
        resumed(|output| {
            live.zfs.resume_send(&ResumeSendArgs {
                stream: ResumeStream {
                    token,
                    embed_data,
                    ..ResumeStream::default()
                },
                output,
                progress: None,
            })
        })
    };
    let compare = |what: &str, token: &str| {
        assert_eq!(our_token(token), cli_token(token), "{what}");
        assert_same(what, &resume(token, false).unwrap(), &zfs_send(&["-t", token]));
        assert_same(
            &format!("{what}, -e"),
            &resume(token, true).unwrap(),
            &zfs_send(&["-e", "-t", token]),
        );
    };

    let full = format!("{}/full", dst.0);
    let token = broken_off(&full, &zfs_send(&[&s2]));
    compare("a full stream", &token);
    receive_by_cli(&["-s", "-u", &full], &resume(&token, false).unwrap()).unwrap();
    let guid = |name: &str| run("zfs", &["get", "-H", "-p", "-o", "value", "guid", name]);
    assert_eq!(guid(&format!("{full}@s2")), guid(&s2));

    let flags = format!("{}/flags", dst.0);
    compare("-L -c -e", &broken_off(&flags, &zfs_send(&["-L", "-c", "-e", &s2])));

    let incremental = format!("{}/incremental", dst.0);
    receive_by_cli(&["-s", "-u", &incremental], &zfs_send(&[&s1])).unwrap();
    let token = broken_off(&incremental, &zfs_send(&["-i", "@s1", &s2]));
    compare("an incremental stream", &token);

    run("zfs", &["bookmark", &s1, &format!("{fs}#b1")]);
    let destroy = |name: &str| {
        let snapshots = [name];
        live.zfs
            .destroy_snapshots(&DestroySnapshotsArgs {
                snapshots: Snapshots::Named(&snapshots),
                ..DestroySnapshotsArgs::default()
            })
            .unwrap();
    };
    destroy(&s1);
    compare("an incremental stream whose source is now a bookmark", &token);
    let moved = format!("{fs}@moved");
    live.zfs
        .rename_snapshot(&RenameSnapshotArgs {
            snapshot: &s2,
            to: &moved,
            recursive: false,
            no_unmount: false,
        })
        .unwrap();
    compare("a stream whose snapshot was renamed", &token);

    destroy(&moved);
    let copy = format!("{full}@s2");
    let e = resume(&token, false).unwrap_err();
    assert!(
        matches!(&e, Error::Replication { resource, reason: ReplicationError::NotEarlier(from) }
            if *resource == copy && *from == format!("{fs}#b1")),
        "{e:?}"
    );
    assert!(cli_refusal(&["-t", &token]).contains(&format!("cannot send '{copy}'")));
    live.zfs
        .destroy_resource(&DestroyResourceArgs {
            resource: &full,
            recursive: true,
            ..DestroyResourceArgs::default()
        })
        .unwrap();
    let e = resume(&token, false).unwrap_err();
    assert!(
        matches!(&e, Error::Replication { reason: ReplicationError::ResumeSnapshotGone(name), .. } if *name == s2),
        "{e:?}"
    );
    assert!(cli_refusal(&["-t", &token]).contains("used in the initial send no longer exists"));
    create_snapshot_tree(&live, fs, "s2", &[]);
    let e = resume(&token, false).unwrap_err();
    assert!(
        matches!(&e, Error::Replication { reason: ReplicationError::ResumeSnapshotChanged(name), .. } if *name == s2),
        "{e:?}"
    );
    assert!(cli_refusal(&["-t", &token]).contains("is no longer the same snapshot used in the initial send"));
}

type Expected = fn(&ReplicationError, &str) -> bool;

#[test]
fn a_send_of_a_snapshot_that_is_gone_names_the_one_zfs_send_cannot_open() {
    let Some(live) = live() else { return };
    let fs = format!("{}/fs", live.pool);
    let (gone, second) = (format!("{fs}@nope"), format!("{fs}@second"));
    let missing: Expected = |r, n| matches!(r, ReplicationError::MissingSnapshot(m) if m == n);
    let no_source: Expected = |r, n| matches!(r, ReplicationError::NoIncrementalSource(m) if m == n);
    let cases: [(&[&str], SendStream<'_>, Expected); 5] = [
        (
            &[&gone],
            SendStream {
                snapshot: &gone,
                ..SendStream::default()
            },
            missing,
        ),
        (
            &["-R", &gone],
            SendStream {
                snapshot: &gone,
                replicate: true,
                ..SendStream::default()
            },
            missing,
        ),
        (
            &["-p", &gone],
            SendStream {
                snapshot: &gone,
                properties: true,
                ..SendStream::default()
            },
            missing,
        ),
        (
            &["-i", "@nope", &second],
            SendStream {
                snapshot: &second,
                from_name: Some("@nope"),
                ..SendStream::default()
            },
            no_source,
        ),
        (
            &["-R", "-I", "@nope", &second],
            SendStream {
                snapshot: &second,
                from_name: Some("@nope"),
                intermediates: true,
                replicate: true,
                ..SendStream::default()
            },
            no_source,
        ),
    ];
    for (args, stream, expected) in cases {
        let said = cli_refusal(args);
        assert!(
            said.contains(&format!("cannot open '{gone}': dataset does not exist")),
            "{args:?}: {said}"
        );
        let e = ours(&live.zfs, stream, None).unwrap_err();
        let Error::Replication { reason, .. } = &e else {
            panic!("{args:?}: {e:?}")
        };
        assert!(expected(reason, &gone), "{args:?}: {reason:?}");
    }
}
