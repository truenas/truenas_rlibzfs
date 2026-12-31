// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::AsRawFd;
use std::sync::Arc;
use truenas_ros::secrets::Secret;

use truenas_zfs_ioctl::testing::{broken_pipe_blocked, pipe_size_of, secret_memory};
use truenas_zfs_ioctl::{Errno, Ioc, REPLAY_RECORD_LEN};

use super::*;
use crate::replication::resume::tests::{fields, token_of};
use crate::resource::DMU_OST_ZFS;
use crate::resource::encryption::{KeyFormat, NewKeySource};
use crate::snapshot::model::{Model, guid, kernel, state};

fn source(frees: usize) -> Model {
    let mut model = Model::new(
        &[("pool", 1), ("pool/src", 2), ("pool/src@s1", 3), ("pool/src@s2", 4)],
        &[],
    );
    model.streams = Some(frees);
    model
}

fn with_s1() -> Model {
    let mut model = source(0);
    model.resources.insert("pool/dst".into(), (DMU_OST_ZFS, 5));
    model.resources.insert("pool/dst@s1".into(), (DMU_OST_ZFS, 5));
    model.guids.insert("pool/dst@s1".into(), guid("pool/src@s1"));
    model
}

fn replicated(model: Model, args: &LocalReplicateArgs<'_>) -> (Result<ReceiveSummary, Error>, Model) {
    let (zfs, shared) = kernel(model);
    let mut args = args.clone();
    args.mount = false;
    let result = zfs.local_replicate(&args);
    (result, std::mem::take(&mut *state(&shared)))
}

fn new(stream: SendStream<'static>) -> LocalReplicateArgs<'static> {
    LocalReplicateArgs::new(LocalStream::New(stream), "pool/dst")
}

#[test]
fn a_replication_receives_what_it_sends_and_logs_one_line_for_both_as_truenas_pylibzfs_words_it() {
    let token = token_of(&fields("pool/src@s1", guid("pool/src@s1")));
    let s1 = SendStream {
        snapshot: "pool/src@s1",
        ..SendStream::default()
    };
    let incremental = SendStream {
        snapshot: "pool/src@s2",
        from_name: Some("pool/src@s1"),
        ..SendStream::default()
    };
    let mut forced = new(SendStream {
        large_blocks: true,
        embed_data: true,
        compressed: true,
        ..incremental
    });
    forced.force = true;
    let mut resumable = new(SendStream { raw: true, ..s1 });
    resumable.resumable = true;
    let mut set = new(s1);
    set.set("compression", "lz4").unwrap();
    let mut excluded = new(s1);
    excluded.exclude("compression").unwrap();
    let mut clone = new(s1);
    clone.target = "pool/clone";
    clone.origin = Some("pool/src@s1");
    let resumed = LocalReplicateArgs::new(
        LocalStream::Resumed(ResumeStream {
            token: &token,
            embed_data: true,
            ..ResumeStream::default()
        }),
        "pool/dst",
    );
    let intermediates = new(SendStream {
        intermediates: true,
        from_name: Some("@s1"),
        ..incremental
    });
    let replicated_tree = new(SendStream {
        snapshot: "pool/src@s2",
        replicate: true,
        properties: true,
        ..SendStream::default()
    });
    let resumed_line = format!("zfs send -e -t {token} | zfs receive -s pool/dst");
    let cases: [(Model, &LocalReplicateArgs<'_>, &str, &[&str]); 9] = [
        (
            source(0),
            &new(s1),
            "zfs send pool/src@s1 | zfs receive pool/dst",
            &["pool/dst@s1"],
        ),
        (
            with_s1(),
            &forced,
            "zfs send -L -e -c -i pool/src@s1 pool/src@s2 | zfs receive -F pool/dst",
            &["pool/dst@s2"],
        ),
        (
            source(0),
            &resumable,
            "zfs send -w pool/src@s1 | zfs receive -s pool/dst",
            &["pool/dst@s1"],
        ),
        (
            source(0),
            &set,
            "zfs send pool/src@s1 | zfs receive pool/dst (with -o property overrides)",
            &["pool/dst@s1"],
        ),
        (
            source(0),
            &excluded,
            "zfs send pool/src@s1 | zfs receive pool/dst (with -o property overrides)",
            &["pool/dst@s1"],
        ),
        (
            source(0),
            &clone,
            "zfs send pool/src@s1 | zfs receive pool/clone (with -o property overrides)",
            &["pool/clone@s1"],
        ),
        (source(0), &resumed, &resumed_line, &["pool/dst@s1"]),
        (
            with_s1(),
            &intermediates,
            "zfs send -I @s1 pool/src@s2 | zfs receive pool/dst",
            &["pool/dst@s2"],
        ),
        (
            source(0),
            &replicated_tree,
            "zfs send -R -p pool/src@s2 | zfs receive pool/dst",
            &["pool/dst@s1", "pool/dst@s2"],
        ),
    ];
    for (model, args, line, received) in cases {
        let (result, model) = replicated(model, args);
        let summary = result.unwrap_or_else(|e| panic!("{line}: {e:?}"));
        let (large_blocks, embed_data, compressed, raw) = match args.stream {
            LocalStream::New(s) => (s.large_blocks, s.embed_data, s.compressed, s.raw),
            LocalStream::Resumed(s) => (s.large_blocks, s.embed_data, s.compressed, s.raw),
        };
        let (_, _, send) = model.sent.iter().find(|(ioc, ..)| *ioc == Ioc::SendNew).unwrap();
        let flags = [
            ("largeblockok", large_blocks || raw),
            ("embedok", embed_data || raw),
            ("compressok", compressed || raw),
            ("rawok", raw),
        ];
        for (flag, asked) in flags {
            assert_eq!(send.contains(flag), asked, "{line}: {flag}");
        }
        assert_eq!(summary.received, received, "{line}");
        for name in received {
            let sent = name.replace("pool/dst", "pool/src").replace("pool/clone", "pool/src");
            assert_eq!(model.guid_of(name), model.guid_of(&sent), "{line}: {name}");
        }
        assert_eq!(model.history(), [format!("p: {line}")]);
    }
}

#[test]
fn a_new_key_for_what_a_replication_receives_reaches_the_receive() {
    if !secret_memory() {
        return;
    }
    let raw: Vec<u8> = (100..132).collect();
    let secret = Secret::new(&raw).unwrap();
    let mut args = new(SendStream {
        snapshot: "pool/src@s1",
        ..SendStream::default()
    });
    args.encryption = Some(NewEncryption::new(KeyFormat::Raw, NewKeySource::Key(&secret)));
    let (result, model) = replicated(source(0), &args);
    result.unwrap();
    let (_, _, recv) = model.sent.iter().find(|(ioc, ..)| *ioc == Ioc::RecvNew).unwrap();
    assert!(recv.contains("hidden_args"));
    assert_eq!(
        model.history(),
        ["p: zfs send pool/src@s1 | zfs receive pool/dst (with -o property overrides)"]
    );
}

#[test]
fn a_failed_send_is_the_cause_of_the_stream_it_cut_short_and_a_failed_receive_of_the_pipe_it_broke() {
    let s1 = new(SendStream {
        snapshot: "pool/src@s1",
        ..SendStream::default()
    });

    let mut model = source(0);
    model.failing = Some((Ioc::SendNew, Errno::EIO));
    let (result, model) = replicated(model, &s1);
    assert_eq!(result.unwrap_err().errno(), Some(Errno::EIO));
    assert!(!model.sent.iter().any(|(ioc, ..)| *ioc == Ioc::RecvNew));
    assert!(model.history().is_empty());

    let mut model = source(1 << 14);
    model.resources.insert("pool/dst".into(), (DMU_OST_ZFS, 5));
    let (result, model) = replicated(model, &s1);
    let e = result.unwrap_err();
    assert!(
        matches!(&e, Error::Replication { reason: ReplicationError::NeedsForce(name), .. } if name == "pool/dst"),
        "{e:?}"
    );
    assert!(model.history().is_empty());

    let mut model = source(2);
    model.send_fails_after = Some((Errno::EIO, 3 * REPLAY_RECORD_LEN));
    let (result, model) = replicated(model, &s1);
    assert_eq!(result.unwrap_err().errno(), Some(Errno::EIO));
    assert!(model.sent.iter().any(|(ioc, ..)| *ioc == Ioc::RecvNew));
    assert!(!model.resources.contains_key("pool/dst@s1"));

    let mut model = source(0);
    model.send_fails_after = Some((Errno::EIO, usize::MAX));
    let (result, model) = replicated(model, &s1);
    assert_eq!(result.unwrap_err().errno(), Some(Errno::EIO));
    assert!(model.resources.contains_key("pool/dst@s1"));
    assert!(model.history().is_empty());
}

#[test]
fn a_failed_send_of_many_snapshots_is_the_cause_of_the_checksum_that_its_closing_record_fails() {
    let mut replicated_tree = source(2);
    replicated_tree.send_fails_after = Some((Errno::EIO, 2 * REPLAY_RECORD_LEN));
    let mut intermediates = with_s1();
    intermediates.streams = Some(2);
    intermediates.send_fails_after = Some((Errno::EIO, 2 * REPLAY_RECORD_LEN));
    let cases = [
        (
            replicated_tree,
            SendStream {
                snapshot: "pool/src@s2",
                replicate: true,
                ..SendStream::default()
            },
        ),
        (
            intermediates,
            SendStream {
                snapshot: "pool/src@s2",
                from_name: Some("@s1"),
                intermediates: true,
                ..SendStream::default()
            },
        ),
    ];
    for (model, stream) in cases {
        let (result, model) = replicated(model, &new(stream));
        let e = result.unwrap_err();
        assert_eq!(e.errno(), Some(Errno::EIO), "{e:?}");
        assert!(model.sent.iter().any(|(ioc, ..)| *ioc == Ioc::RecvNew));
        assert!(!model.resources.contains_key("pool/dst@s2"));
        assert!(model.history().is_empty());
    }
}

#[test]
fn a_replication_whose_receive_is_refused_from_the_start_sends_nothing() {
    let s1 = SendStream {
        snapshot: "pool/src@s1",
        ..SendStream::default()
    };
    let mut bad_target = new(s1);
    bad_target.target = "pool/dst@a@b";
    let mut missing_origin = new(s1);
    missing_origin.target = "pool/clone";
    missing_origin.origin = Some("pool/src@gone");
    let mut compound = new(SendStream { properties: true, ..s1 });
    compound.target = "pool/clone";
    compound.origin = Some("pool/src@s1");
    type Expected = fn(&Error) -> bool;
    let cases: [(LocalReplicateArgs<'_>, Expected); 3] = [
        (bad_target, |e| matches!(e, Error::ResourceRefused { .. })),
        (missing_origin, |e| {
            matches!(
                e,
                Error::Replication {
                    reason: ReplicationError::NoOrigin(_),
                    ..
                }
            )
        }),
        (compound, |e| {
            matches!(
                e,
                Error::Replication {
                    reason: ReplicationError::OriginForCompound,
                    ..
                }
            )
        }),
    ];
    for (args, expected) in cases {
        let (result, model) = replicated(source(0), &args);
        let e = result.unwrap_err();
        assert!(expected(&e), "{e:?}");
        assert!(model.sent.iter().all(|(ioc, ..)| *ioc != Ioc::SendNew), "{e:?}");
    }
}

#[test]
fn a_checksum_the_receive_fails_on_its_own_is_not_blamed_on_the_broken_pipe_the_send_then_gets() {
    let mut model = source(1 << 14);
    model.failing = Some((Ioc::RecvNew, Errno::ECKSUM));
    let (result, _) = replicated(
        model,
        &new(SendStream {
            snapshot: "pool/src@s1",
            ..SendStream::default()
        }),
    );
    let e = result.unwrap_err();
    assert!(
        matches!(
            &e,
            Error::Replication {
                reason: ReplicationError::Incomplete { checksum: true, .. },
                ..
            }
        ),
        "{e:?}"
    );
}

#[test]
fn a_replication_cancelled_part_way_stops_with_an_error_of_its_own_and_one_cancelled_before_sends_nothing() {
    let s1 = new(SendStream {
        snapshot: "pool/src@s1",
        ..SendStream::default()
    });
    let cancel = Arc::new(ReplicationCancel::new().unwrap());
    let with_cancel = LocalReplicateArgs {
        cancel: Some(&cancel),
        ..s1.clone()
    };
    let (result, model) = replicated(source(1 << 14), &with_cancel);
    result.unwrap();
    assert!(model.resources.contains_key("pool/dst@s1"));
    assert_eq!(model.history().len(), 1);

    let mut model = source(1 << 15);
    model.cancel_after = Some((4 * REPLAY_RECORD_LEN, Arc::clone(&cancel)));
    let (result, model) = replicated(model, &with_cancel);
    let e = result.unwrap_err();
    assert!(
        matches!(&e, Error::Replication { reason: ReplicationError::Cancelled, resource } if resource == "pool/dst"),
        "{e:?}"
    );
    assert_eq!(e.errno(), Some(Errno::ECANCELED));
    assert!(!model.resources.contains_key("pool/dst@s1"));
    assert!(model.history().is_empty());

    assert!(cancel.is_cancelled());
    let (result, model) = replicated(source(0), &with_cancel);
    assert!(matches!(
        result,
        Err(Error::Replication {
            reason: ReplicationError::Cancelled,
            ..
        })
    ));
    assert!(model.sent.is_empty());
}

#[test]
fn the_send_of_a_replication_blocks_the_broken_pipe_signal_on_a_thread_of_its_own() {
    let s1 = new(SendStream {
        snapshot: "pool/src@s1",
        ..SendStream::default()
    });
    let cancel = ReplicationCancel::new().unwrap();
    for args in [
        s1.clone(),
        LocalReplicateArgs {
            cancel: Some(&cancel),
            ..s1.clone()
        },
    ] {
        let (result, model) = replicated(source(0), &args);
        result.unwrap();
        assert_eq!(model.sends_block_broken_pipe, [true]);
    }
    assert!(!broken_pipe_blocked());
}

#[test]
fn a_replication_s_pipe_has_the_size_asked_1_mib_unless_asked_otherwise_and_1_mib_when_the_kernel_refuses_more() {
    let granted = |size| {
        let (_, probe) = io::pipe().unwrap();
        set_pipe_size(probe.as_fd(), size).ok()
    };
    let default = pipe_size_of(io::pipe().unwrap().0.as_raw_fd()).unwrap();
    let expected = |asked: usize| granted(asked).or_else(|| granted(1 << 20)).unwrap_or(default);
    let s1 = new(SendStream {
        snapshot: "pool/src@s1",
        ..SendStream::default()
    });
    let asked = |pipe_size| LocalReplicateArgs {
        pipe_size,
        ..s1.clone()
    };
    for (args, size) in [
        (s1.clone(), expected(1 << 20)),
        (asked(Some(4 << 20)), expected(4 << 20)),
        (asked(Some(256 << 10)), expected(256 << 10)),
        (asked(None), default),
    ] {
        let (result, model) = replicated(source(0), &args);
        result.unwrap();
        assert_eq!(model.send_pipes, [Some(size)], "{:?}", args.pipe_size);
    }
}
