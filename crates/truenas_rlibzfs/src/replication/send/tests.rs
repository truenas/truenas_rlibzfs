// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::{Cursor, Read};
use std::os::unix::net::UnixStream;

use truenas_zfs_ioctl::{Errno, Ioc, REPLAY_RECORD_LEN};

use super::*;
use crate::replication::stream::read_begin;
use crate::snapshot::model::{Model, kernel, reason, state};

fn model(resources: &[(&str, u64)], clones: &[(&str, &str)]) -> Model {
    let mut model = Model::new(resources, &[]);
    for &(clone, origin) in clones {
        model.origins.insert(clone.to_owned(), origin.to_owned());
    }
    model
}

fn job(model: Model, stream: SendStream<'_>) -> Result<SendJob, Error> {
    send_job(&kernel(model).0, &stream)
}

fn streams(job: &SendJob) -> Vec<(&str, Option<&str>)> {
    job.plan
        .streams
        .iter()
        .map(|sub| (sub.snapshot.as_str(), sub.from.as_deref()))
        .collect()
}

const FOUR: [(&str, u64); 5] = [
    ("pool/f", 1),
    ("pool/f@s1", 10),
    ("pool/f@s2", 20),
    ("pool/f@s3", 30),
    ("pool/f@s4", 40),
];

#[test]
fn a_replication_sends_each_filesystem_after_the_one_above_it_and_each_clone_after_its_origin() {
    let tree = model(
        &[
            ("pool/r", 1),
            ("pool/r@s1", 10),
            ("pool/r@s2", 20),
            ("pool/r/a", 15),
            ("pool/r/a@s2", 20),
            ("pool/r/a/x", 16),
            ("pool/r/a/x@s2", 20),
            ("pool/r/b", 2),
            ("pool/r/b@s1", 10),
            ("pool/r/b@s2", 20),
        ],
        &[("pool/r/a", "pool/r/b@s1")],
    );
    let stream = SendStream {
        snapshot: "pool/r@s2",
        replicate: true,
        ..SendStream::default()
    };
    let job = job(tree, stream).unwrap();
    assert_eq!(
        streams(&job),
        [
            ("pool/r@s1", None),
            ("pool/r@s2", Some("pool/r@s1")),
            ("pool/r/b@s1", None),
            ("pool/r/b@s2", Some("pool/r/b@s1")),
            ("pool/r/a@s2", Some("pool/r/b@s1")),
            ("pool/r/a/x@s2", None),
        ]
    );
    assert_eq!(job.plan.streams[4].estimate_from, None);
    assert_eq!(
        job.plan.holds,
        [
            "pool/r@s1",
            "pool/r@s2",
            "pool/r/b@s1",
            "pool/r/b@s2",
            "pool/r/a@s2",
            "pool/r/a/x@s2"
        ]
    );
    assert!(stream.is_compound() && !stream.is_single() && job.header.is_some());
}

#[test]
fn a_replication_of_a_clone_of_a_snapshot_beneath_it_is_refused_with_what_waits_on_it_before_anything_is_written() {
    let tree = || {
        model(
            &[
                ("pool/t", 1),
                ("pool/t@s1", 10),
                ("pool/t@s2", 20),
                ("pool/t/a", 2),
                ("pool/t/a@s2", 20),
                ("pool/t/a/k", 15),
                ("pool/t/a/k@s1", 10),
                ("pool/t/a/k@s2", 20),
                ("pool/t/a/k/c", 16),
                ("pool/t/a/k/c@s2", 20),
                ("pool/t/b", 3),
                ("pool/t/b@s2", 20),
            ],
            &[("pool/t/a", "pool/t/a/k@s1")],
        )
    };
    for from in [None, Some("@s1")] {
        let stream = SendStream {
            snapshot: "pool/t@s2",
            from_name: from,
            replicate: true,
            ..SendStream::default()
        };
        let ReplicationError::DependencyCycle(waiting) = reason(job(tree(), stream).unwrap_err()) else {
            panic!("{from:?}: not refused for its cycle");
        };
        assert_eq!(waiting, ["pool/t/a", "pool/t/a/k", "pool/t/a/k/c"], "{from:?}");
        let (zfs, model) = kernel(tree());
        let (mut reader, writer) = io::pipe().unwrap();
        zfs.send(&SendArgs {
            stream,
            output: writer.as_fd(),
            progress: None,
        })
        .unwrap_err();
        drop(writer);
        let mut out = Vec::new();
        reader.read_to_end(&mut out).unwrap();
        assert!(out.is_empty(), "{from:?}");
        let sent: Vec<Ioc> = state(&model).sent.iter().map(|(ioc, ..)| *ioc).collect();
        assert!(
            !sent.iter().any(|ioc| matches!(ioc, Ioc::Hold | Ioc::SendNew)),
            "{from:?}: {sent:?}"
        );
    }
}

#[test]
fn a_replication_from_a_snapshot_skips_the_ones_between_unless_a_clone_was_made_from_one() {
    let mut resources = vec![("pool/r", 1), ("pool/r@s1", 10), ("pool/r@s2", 20), ("pool/r@s3", 30)];
    let stream = SendStream {
        snapshot: "pool/r@s3",
        from_name: Some("@s1"),
        replicate: true,
        ..SendStream::default()
    };
    let without = job(model(&resources, &[]), stream).unwrap();
    assert_eq!(streams(&without), [("pool/r@s3", Some("pool/r@s1"))]);
    assert_eq!(without.plan.holds, ["pool/r@s1", "pool/r@s3"]);
    resources.extend([("pool/r/k", 25), ("pool/r/k@s3", 30)]);
    let with = job(model(&resources, &[("pool/r/k", "pool/r@s2")]), stream).unwrap();
    assert_eq!(
        streams(&with),
        [
            ("pool/r@s2", Some("pool/r@s1")),
            ("pool/r@s3", Some("pool/r@s2")),
            ("pool/r/k@s3", Some("pool/r@s2")),
        ]
    );
    assert_eq!(with.plan.streams[2].estimate_from, None);
}

#[test]
fn a_replicated_filesystem_without_the_incremental_source_goes_whole() {
    let tree = model(
        &[
            ("pool/r", 1),
            ("pool/r@s1", 10),
            ("pool/r@s2", 20),
            ("pool/r/n", 15),
            ("pool/r/n@s2", 20),
        ],
        &[],
    );
    let stream = SendStream {
        snapshot: "pool/r@s2",
        from_name: Some("pool/r@s1"),
        replicate: true,
        ..SendStream::default()
    };
    assert_eq!(
        streams(&job(tree, stream).unwrap()),
        [("pool/r@s2", Some("pool/r@s1")), ("pool/r/n@s2", None)]
    );
}

#[test]
fn intermediates_go_each_from_the_one_before_and_a_clone_s_first_from_its_origin() {
    let stream = SendStream {
        snapshot: "pool/f@s4",
        from_name: Some("@s2"),
        intermediates: true,
        ..SendStream::default()
    };
    let job_of = job(model(&FOUR, &[]), stream).unwrap();
    assert_eq!(
        streams(&job_of),
        [("pool/f@s3", Some("pool/f@s2")), ("pool/f@s4", Some("pool/f@s3"))]
    );
    assert_eq!(job_of.plan.holds, ["pool/f@s2", "pool/f@s3", "pool/f@s4"]);
    assert!(stream.is_compound() && job_of.header.is_none());
    let mut resources = FOUR.to_vec();
    resources.extend([("pool/c", 25), ("pool/c@s3", 35), ("pool/c@s5", 50)]);
    let clone = SendStream {
        snapshot: "pool/c@s5",
        from_name: Some("pool/f@s2"),
        intermediates: true,
        ..SendStream::default()
    };
    let job_of = job(model(&resources, &[("pool/c", "pool/f@s2")]), clone).unwrap();
    assert_eq!(
        streams(&job_of),
        [("pool/c@s3", Some("pool/f@s2")), ("pool/c@s5", Some("pool/c@s3"))]
    );
    let estimates: Vec<Option<&str>> = job_of
        .plan
        .streams
        .iter()
        .map(|sub| sub.estimate_from.as_deref())
        .collect();
    assert_eq!(estimates, [None, Some("pool/c@s3")]);
}

#[test]
fn an_incremental_source_after_the_snapshot_sent_fails_before_anything_is_sent() {
    let replicate = SendStream {
        snapshot: "pool/f@s2",
        from_name: Some("@s3"),
        replicate: true,
        ..SendStream::default()
    };
    let not_earlier = reason(job(model(&FOUR, &[]), replicate).unwrap_err());
    assert!(
        matches!(&not_earlier, ReplicationError::NotEarlier(name) if name == "pool/f@s3"),
        "{not_earlier:?}"
    );
    let intermediates = SendStream {
        replicate: false,
        intermediates: true,
        ..replicate
    };
    let missing = reason(job(model(&FOUR, &[]), intermediates).unwrap_err());
    assert!(
        matches!(&missing, ReplicationError::NoIncrementalSource(name) if name == "pool/f@s3"),
        "{missing:?}"
    );
}

#[test]
fn a_send_of_many_snapshots_takes_a_snapshot_of_its_own_or_its_origin_as_source_and_intermediates_need_one() {
    let refused = |from, intermediates| {
        let stream = SendStream {
            snapshot: "pool/f@s4",
            from_name: from,
            intermediates,
            replicate: !intermediates,
            ..SendStream::default()
        };
        let mut resources = FOUR.to_vec();
        resources.extend([("pool/g", 1), ("pool/g@s1", 10)]);
        job(model(&resources, &[]), stream).unwrap_err()
    };
    let bookmark = reason(refused(Some("#b"), false));
    assert!(
        matches!(&bookmark, ReplicationError::BookmarkWithMany(name) if name == "pool/f#b"),
        "{bookmark:?}"
    );
    let other = reason(refused(Some("pool/g@s1"), false));
    assert!(
        matches!(&other, ReplicationError::NotSameFilesystem(name) if name == "pool/g@s1"),
        "{other:?}"
    );
    assert!(matches!(
        reason(refused(None, true)),
        ReplicationError::IntermediatesNeedFrom
    ));
    let gone = reason(refused(Some("@nope"), true));
    assert!(
        matches!(&gone, ReplicationError::NoIncrementalSource(name) if name == "pool/f@nope"),
        "{gone:?}"
    );
    assert!(matches!(
        refused(Some("s1"), false),
        Error::ResourceRefused {
            reason: ResourceRefusal::BadName(NameError::MissingSnapshotDelimiter),
            ..
        }
    ));
    let missing = SendStream {
        snapshot: "pool/f@nope",
        ..SendStream::default()
    };
    assert!(matches!(
        reason(job(model(&FOUR, &[]), missing).unwrap_err()),
        ReplicationError::MissingSnapshot(_)
    ));
}

#[test]
fn a_single_send_takes_a_source_from_its_own_history_only_and_any_bookmark() {
    let mut resources = FOUR.to_vec();
    resources.extend([("pool/c", 25), ("pool/c@s3", 35)]);
    let single = |from| {
        let stream = SendStream {
            snapshot: "pool/c@s3",
            from_name: Some(from),
            ..SendStream::default()
        };
        job(model(&resources, &[("pool/c", "pool/f@s2")]), stream)
    };
    for from in ["pool/f@s1", "pool/f@s2", "#b"] {
        let job = single(from).unwrap();
        let expected = from
            .strip_prefix('#')
            .map_or(from.to_owned(), |b| format!("pool/c#{b}"));
        assert_eq!(streams(&job), [("pool/c@s3", Some(expected.as_str()))]);
        assert!(job.plan.holds.is_empty());
    }
    let gone = reason(single("@nope").unwrap_err());
    assert!(
        matches!(&gone, ReplicationError::NoIncrementalSource(name) if name == "pool/c@nope"),
        "{gone:?}"
    );
    let after_origin = reason(single("pool/f@s3").unwrap_err());
    assert!(
        matches!(&after_origin, ReplicationError::NotEarlier(name) if name == "pool/f@s3"),
        "{after_origin:?}"
    );
    let stream = SendStream {
        snapshot: "pool/f@s2",
        from_name: Some("@s4"),
        properties: true,
        ..SendStream::default()
    };
    assert!(matches!(
        reason(job(model(&FOUR, &[]), stream).unwrap_err()),
        ReplicationError::NotEarlier(_)
    ));
    let with_props = SendStream {
        from_name: Some("@s1"),
        ..stream
    };
    let job_of = job(model(&FOUR, &[]), with_props).unwrap();
    assert!(with_props.is_single() && with_props.is_compound() && job_of.header.is_some());
}

fn records(out: &[u8]) -> (u32, usize) {
    let begin = read_begin(&mut Cursor::new(out)).unwrap().unwrap();
    let header = REPLAY_RECORD_LEN + begin.begin.payload_len as usize;
    assert_eq!(
        out[header..header + REPLAY_RECORD_LEN][..4],
        5u32.to_ne_bytes(),
        "an END record"
    );
    (begin.begin.payload_len, (out.len() - header) / REPLAY_RECORD_LEN)
}

fn sends(model: &std::sync::Arc<std::sync::Mutex<Model>>) -> Vec<(String, Option<String>)> {
    state(model)
        .sent
        .iter()
        .filter(|(ioc, ..)| *ioc == Ioc::SendNew)
        .map(|(_, name, sent)| (name.clone(), sent.lookup::<&str>("fromsnap").ok().map(str::to_owned)))
        .collect()
}

#[test]
fn a_compound_stream_ends_after_a_failed_snapshot_and_holds_what_it_sends_until_then() {
    let mut failing = model(&FOUR, &[]);
    failing.failing_for = Some((Ioc::SendNew, "pool/f@s3".to_owned(), Errno::EIO));
    let (zfs, model) = kernel(failing);
    let (mut reader, writer) = io::pipe().unwrap();
    let args = SendArgs {
        stream: SendStream {
            snapshot: "pool/f@s4",
            from_name: Some("@s1"),
            intermediates: true,
            ..SendStream::default()
        },
        output: writer.as_fd(),
        progress: None,
    };
    let e = zfs.send(&args).unwrap_err();
    assert_eq!(e.errno(), Some(Errno::EIO), "{e:?}");
    drop(writer);
    let mut out = Vec::new();
    reader.read_to_end(&mut out).unwrap();
    assert_eq!(records(&out), (0, 2));
    assert_eq!(out[out.len() - REPLAY_RECORD_LEN..], end_record(None));
    assert_eq!(
        sends(&model),
        [
            ("pool/f@s2".to_owned(), Some("pool/f@s1".to_owned())),
            ("pool/f@s3".to_owned(), Some("pool/f@s2".to_owned())),
        ]
    );
    assert_eq!(state(&model).sends_held, [true, true]);
    let held = state(&model).holds.clone();
    let tag = format!(".send-{}-", std::process::id());
    assert_eq!(
        held.keys().collect::<Vec<_>>(),
        ["pool/f@s1", "pool/f@s2", "pool/f@s3", "pool/f@s4"]
    );
    assert!(
        held.values().all(|tags| tags.keys().all(|t| t.starts_with(&tag))),
        "{held:?}"
    );
}

#[test]
fn a_single_stream_with_properties_ends_only_once_it_was_sent_and_holds_nothing() {
    let run = |failing: bool, socket: bool| {
        let mut tree = model(&FOUR, &[]);
        if failing {
            tree.failing_for = Some((Ioc::SendNew, "pool/f@s3".to_owned(), Errno::EIO));
        }
        let (zfs, model) = kernel(tree);
        let stream = SendStream {
            snapshot: "pool/f@s3",
            from_name: Some("@s1"),
            properties: true,
            ..SendStream::default()
        };
        let mut out = Vec::new();
        let sent = if socket {
            let (mut reader, writer) = UnixStream::pair().unwrap();
            let sent = zfs.send(&SendArgs {
                stream,
                output: writer.as_fd(),
                progress: None,
            });
            drop(writer);
            reader.read_to_end(&mut out).unwrap();
            sent
        } else {
            let (mut reader, writer) = io::pipe().unwrap();
            let sent = zfs.send(&SendArgs {
                stream,
                output: writer.as_fd(),
                progress: None,
            });
            drop(writer);
            reader.read_to_end(&mut out).unwrap();
            sent
        };
        let holds = state(&model).sent.iter().filter(|(ioc, ..)| *ioc == Ioc::Hold).count();
        (sent.map_err(|e| e.errno()), out, holds, sends(&model))
    };
    let (sent, out, holds, calls) = run(false, false);
    assert_eq!(sent, Ok(()));
    let (len, ends) = records(&out);
    assert!(len > 0);
    assert_eq!((ends, holds), (2, 0));
    assert_eq!(calls, [("pool/f@s3".to_owned(), Some("pool/f@s1".to_owned()))]);
    let (sent, wrapped, ..) = run(false, true);
    assert_eq!((sent, &wrapped), (Ok(()), &out));
    let (sent, out, ..) = run(true, false);
    assert_eq!(sent, Err(Some(Errno::EIO)));
    assert_eq!(records(&out).1, 1);
}

#[test]
fn an_estimate_adds_up_each_stream_from_the_snapshot_before_it_and_a_clone_s_first_from_nothing() {
    let mut resources = FOUR.to_vec();
    resources.extend([("pool/c", 25), ("pool/c@s3", 35), ("pool/c@s5", 50)]);
    let (zfs, model) = kernel(model(&resources, &[("pool/c", "pool/f@s2")]));
    let stream = SendStream {
        snapshot: "pool/c@s5",
        from_name: Some("pool/f@s2"),
        intermediates: true,
        ..SendStream::default()
    };
    assert_eq!(zfs.estimate_send_size(&stream).unwrap(), 2000);
    let asked: Vec<(String, Option<String>)> = state(&model)
        .sent
        .iter()
        .filter(|(ioc, ..)| *ioc == Ioc::SendSpace)
        .map(|(_, name, sent)| (name.clone(), sent.lookup::<&str>("from").ok().map(str::to_owned)))
        .collect();
    assert_eq!(
        asked,
        [
            ("pool/c@s3".to_owned(), None),
            ("pool/c@s5".to_owned(), Some("pool/c@s3".to_owned())),
        ]
    );
    assert!(sends(&model).is_empty());
}

#[test]
fn a_send_of_many_snapshots_holds_nothing_on_a_read_only_pool_or_one_older_than_user_holds() {
    let holds = |props: &[(&str, u64)]| {
        let mut tree = model(&FOUR, &[]);
        for &(prop, value) in props {
            let mut entry = truenas_nvpair::NvList::new();
            entry.push("value", value).unwrap();
            tree.pool.push(prop, entry).unwrap();
        }
        let (zfs, model) = kernel(tree);
        let stream = SendStream {
            snapshot: "pool/f@s4",
            from_name: Some("@s3"),
            intermediates: true,
            ..SendStream::default()
        };
        ours_to_nothing(&zfs, stream);
        state(&model).sent.iter().filter(|(ioc, ..)| *ioc == Ioc::Hold).count()
    };
    assert_eq!(holds(&[]), 1);
    assert_eq!(holds(&[("version", 5000), ("readonly", 0)]), 1);
    assert_eq!(holds(&[("version", 5000), ("readonly", 1)]), 0);
    assert_eq!(holds(&[("version", 17)]), 0);
    assert_eq!(holds(&[("version", 18)]), 1);
}

fn ours_to_nothing(zfs: &Zfs, stream: SendStream<'_>) {
    let (mut reader, writer) = io::pipe().unwrap();
    zfs.send(&SendArgs {
        stream,
        output: writer.as_fd(),
        progress: None,
    })
    .unwrap();
    drop(writer);
    reader.read_to_end(&mut Vec::new()).unwrap();
}

#[test]
fn an_output_not_open_for_writing_is_refused_before_anything_is_held_or_sent() {
    let (zfs, model) = kernel(model(&FOUR, &[]));
    let read_only = std::fs::File::open("/dev/null").unwrap();
    let e = zfs
        .send(&SendArgs {
            stream: SendStream {
                snapshot: "pool/f@s4",
                from_name: Some("@s1"),
                intermediates: true,
                ..SendStream::default()
            },
            output: read_only.as_fd(),
            progress: None,
        })
        .unwrap_err();
    assert_eq!(e.errno(), Some(Errno::EBADF), "{e:?}");
    let changes: Vec<Ioc> = state(&model).sent.iter().map(|(ioc, ..)| *ioc).collect();
    assert!(
        !changes.iter().any(|ioc| matches!(ioc, Ioc::Hold | Ioc::SendNew)),
        "{changes:?}"
    );
}

#[test]
fn a_raw_stream_asks_for_what_zfs_send_w_asks_for_and_each_flag_alone_for_itself() {
    let asked = |stream: SendStream<'_>| {
        let (zfs, model) = kernel(model(&FOUR, &[]));
        ours_to_nothing(&zfs, stream);
        let sent = state(&model)
            .sent
            .iter()
            .find(|(ioc, ..)| *ioc == Ioc::SendNew)
            .map(|(_, _, sent)| sent.clone())
            .unwrap();
        let mut flags: Vec<&str> = ["largeblockok", "embedok", "compressok", "rawok"]
            .into_iter()
            .filter(|flag| sent.contains(flag))
            .collect();
        flags.sort_unstable();
        flags
    };
    let base = SendStream {
        snapshot: "pool/f@s1",
        ..SendStream::default()
    };
    assert_eq!(
        asked(SendStream { raw: true, ..base }),
        ["compressok", "embedok", "largeblockok", "rawok"]
    );
    assert_eq!(
        asked(SendStream {
            large_blocks: true,
            ..base
        }),
        ["largeblockok"]
    );
    assert_eq!(
        asked(SendStream {
            embed_data: true,
            ..base
        }),
        ["embedok"]
    );
    assert_eq!(
        asked(SendStream {
            compressed: true,
            ..base
        }),
        ["compressok"]
    );
    assert!(asked(base).is_empty());
}
