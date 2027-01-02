// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::fd::AsFd;
use std::path::Path;
use std::process::Command;

use common::{
    Live, Scratch, as_root, as_user, create_filesystem, create_snapshot_tree, create_snapshots, create_volume, fill,
    immutable, live, mountpoint, polled, pylibzfs, receive_by_cli, resume_token, run, soon, zfs_send,
};
use truenas_rlibzfs::{
    CloneSnapshotArgs, CreateResourceArgs, DestroyResourceArgs, DestroySnapshotsArgs, Errno, Error, KeyFormat,
    LocalReplicateArgs, LocalStream, NewEncryption, NewKeySource, NewResource, PoolHistoryArgs, ReceiveArgs,
    ReceiveSummary, RenameResourceArgs, RenameSnapshotArgs, ReplicationError, ResumeStream, SendProgress, SendStatus,
    SendStream, Snapshots, UnmountResourceArgs,
};

const UNSHARED: &[&str] = &[
    "creation",
    "createtxg",
    "objsetid",
    "used",
    "available",
    "referenced",
    "compressratio",
    "refcompressratio",
    "usedbysnapshots",
    "usedbydataset",
    "usedbychildren",
    "usedbyrefreservation",
    "logicalused",
    "logicalreferenced",
    "written",
    "snapshots_changed",
];

#[derive(Clone, Copy, Debug)]
struct Settings<'c> {
    force: bool,
    resumable: bool,
    mount: bool,
    origin: Option<&'c str>,
    encryption: Option<NewEncryption<'c>>,
    set: &'c [(&'c str, &'c str)],
    exclude: &'c [&'c str],
}

const PLAIN: Settings<'static> = Settings {
    force: false,
    resumable: false,
    mount: true,
    origin: None,
    encryption: None,
    set: &[],
    exclude: &[],
};

const FORCED: Settings<'static> = Settings { force: true, ..PLAIN };

const RESUMABLE: Settings<'static> = Settings {
    resumable: true,
    ..PLAIN
};

impl Settings<'_> {
    fn flags(&self) -> Vec<String> {
        let mut flags: Vec<String> = [(self.force, "-F"), (self.resumable, "-s"), (!self.mount, "-u")]
            .into_iter()
            .filter(|(on, _)| *on)
            .map(|(_, flag)| flag.to_owned())
            .collect();
        let mut option = |flag: &str, value: String| flags.extend([flag.to_owned(), value]);
        if let Some(origin) = self.origin {
            option("-o", format!("origin={origin}"));
        }
        for (prop, value) in self.set {
            option("-o", format!("{prop}={value}"));
        }
        for prop in self.exclude {
            option("-x", (*prop).to_owned());
        }
        if let Some(encryption) = self.encryption {
            let NewKeySource::Location(location) = encryption.key else {
                panic!("zfs receive reads a new key from a file here")
            };
            let format = match encryption.format {
                KeyFormat::Raw => "raw",
                KeyFormat::Hex => "hex",
                KeyFormat::Passphrase => "passphrase",
            };
            option("-o", "encryption=on".to_owned());
            option("-o", format!("keyformat={format}"));
            option("-o", format!("keylocation={location}"));
            if encryption.format == KeyFormat::Passphrase {
                option("-o", format!("pbkdf2iters={}", encryption.pbkdf2_iterations));
            }
        }
        flags
    }
}

fn zfs_receive(target: &str, stream: &[u8], settings: Settings<'_>) -> Result<(), String> {
    let flags = settings.flags();
    let args: Vec<&str> = flags.iter().map(String::as_str).chain([target]).collect();
    receive_by_cli(&args, stream)
}

fn ours(live: &Live, target: &str, stream: &[u8], settings: Settings<'_>) -> Result<ReceiveSummary, Error> {
    let (reader, mut writer) = std::io::pipe().unwrap();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            let _ = writer.write_all(stream);
        });
        let mut args = ReceiveArgs::new(target, reader.as_fd());
        args.force = settings.force;
        args.resumable = settings.resumable;
        args.mount = settings.mount;
        args.origin = settings.origin;
        args.encryption = settings.encryption;
        for (prop, value) in settings.set {
            match value.parse::<u64>() {
                Ok(number) => args.set(prop, number),
                Err(_) => args.set(prop, *value),
            }
            .unwrap();
        }
        for prop in settings.exclude {
            args.exclude(prop).unwrap();
        }
        let received = live.zfs.receive(&args);
        drop(reader);
        received
    })
}

fn exists(name: &str) -> bool {
    Command::new("zfs")
        .args(["list", "-H", name])
        .output()
        .unwrap()
        .status
        .success()
}

fn gone(scratch: &Scratch) {
    assert!(
        soon(|| {
            scratch.destroy();
            !exists(&scratch.0)
        }),
        "{} could not be destroyed",
        scratch.0
    );
}

fn target(live: &Live, name: &str) -> Scratch {
    let scratch = Scratch(format!("{}/{name}", live.pool));
    gone(&scratch);
    scratch
}

type Tree = BTreeMap<String, BTreeMap<String, (String, String)>>;

fn tree(top: &str) -> Tree {
    let mut tree = Tree::new();
    for line in run("zfs", &["get", "-Hp", "-r", "-t", "all", "all", top]).lines() {
        let fields: Vec<String> = line.splitn(4, '\t').map(|field| field.replace(top, "TOP")).collect();
        let [name, prop, value, source] = &fields[..] else {
            panic!("{line:?}")
        };
        if UNSHARED.contains(&prop.as_str()) || (prop == "guid" && !name.contains('@')) {
            continue;
        }
        tree.entry(name.clone())
            .or_default()
            .insert(prop.clone(), (value.clone(), source.clone()));
    }
    tree
}

fn assert_same_tree(what: &str, cli: &str, ours: &str) {
    let (cli, ours) = (tree(cli), tree(ours));
    let names: BTreeSet<&String> = cli.keys().chain(ours.keys()).collect();
    let mut differences = Vec::new();
    for name in names {
        let (Some(theirs), Some(mine)) = (cli.get(name), ours.get(name)) else {
            let side = if cli.contains_key(name) {
                "zfs receive"
            } else {
                "the crate"
            };
            differences.push(format!("{name} only from {side}"));
            continue;
        };
        let props: BTreeSet<&String> = theirs.keys().chain(mine.keys()).collect();
        for prop in props {
            if theirs.get(prop) != mine.get(prop) {
                differences.push(format!(
                    "{name} {prop}: zfs receive {:?}, the crate {:?}",
                    theirs.get(prop),
                    mine.get(prop)
                ));
            }
        }
    }
    assert!(differences.is_empty(), "{what}:\n{}", differences.join("\n"));
}

fn compare(
    live: &Live,
    what: &str,
    (cli_top, ours_top): (&str, &str),
    stream: &[u8],
    settings: Settings<'_>,
) -> ReceiveSummary {
    zfs_receive(cli_top, stream, settings).unwrap_or_else(|e| panic!("{what}: zfs receive: {e}"));
    let summary = ours(live, ours_top, stream, settings).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert!(summary.not_mounted.is_empty(), "{what}: {:?}", summary.not_mounted);
    summary
}

fn tops(live: &Live, name: &str) -> (Scratch, Scratch) {
    (
        target(live, &format!("{name}-cli")),
        target(live, &format!("{name}-ours")),
    )
}

fn source(live: &Live, name: &str) -> Scratch {
    let top = Scratch::create(live, name, &["compression=lz4", "user:x=one"]);
    let fs = top.0.as_str();
    let child = format!("{fs}/child");
    create_filesystem(live, &child, &["atime=off", "recordsize=65536"], true);
    create_volume(live, &format!("{fs}/vol"), 4 << 20);
    fill(fs, "a", 512 << 10, 1);
    fill(&child, "a", 256 << 10, 2);
    create_snapshot_tree(live, fs, "s1", &[]);
    let mid = format!("{fs}/mid");
    create_filesystem(live, &mid, &[], true);
    fill(&mid, "a", 128 << 10, 3);
    fill(fs, "b", 512 << 10, 4);
    create_snapshot_tree(live, fs, "s2", &[("user:snap", "two")]);
    let clone = format!("{fs}/clone");
    let origin = format!("{child}@s1");
    let mut args = CloneSnapshotArgs::new(&origin, &clone);
    args.mount = true;
    live.zfs.clone_snapshot(&args).unwrap();
    fill(&clone, "c", 128 << 10, 5);
    fill(fs, "c", 512 << 10, 6);
    create_snapshot_tree(live, fs, "s3", &[]);
    top
}

#[test]
fn each_stream_received_here_leaves_the_tree_zfs_receive_leaves() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let src = source(&live, "recv-src");
    let fs = src.0.as_str();
    let snap = |name: &str| format!("{fs}@{name}");
    let (s1, s2, s3) = (snap("s1"), snap("s2"), snap("s3"));
    let (cli_top, ours_top) = tops(&live, "recv");
    let both = (cli_top.0.as_str(), ours_top.0.as_str());
    let fresh = || {
        gone(&cli_top);
        gone(&ours_top);
    };
    let same = |what: &str| assert_same_tree(what, &cli_top.0, &ours_top.0);

    fresh();
    compare(&live, "full", both, &zfs_send(&[&s1]), PLAIN);
    same("zfs send s1 | zfs receive");
    compare(&live, "incremental", both, &zfs_send(&["-i", "@s1", &s2]), PLAIN);
    same("zfs send -i @s1 s2 | zfs receive");
    let summary = compare(&live, "again", both, &zfs_send(&["-I", "@s1", &s3]), PLAIN);
    assert_eq!(summary.skipped, [format!("{}@s2", ours_top.0)]);
    same("zfs send -I @s1 s3 | zfs receive, which skips s2");

    fresh();
    compare(&live, "properties", both, &zfs_send(&["-p", &s2]), PLAIN);
    same("zfs send -p s2 | zfs receive");

    fresh();
    compare(&live, "replication", both, &zfs_send(&["-R", &s3]), PLAIN);
    same("zfs send -R s3 | zfs receive");

    fresh();
    compare(&live, "replication", both, &zfs_send(&["-R", &s1]), PLAIN);
    compare(
        &live,
        "incremental replication",
        both,
        &zfs_send(&["-R", "-I", "@s1", &s3]),
        FORCED,
    );
    same("zfs send -R -I @s1 s3 | zfs receive -F");

    fresh();
    let unmounted = Settings { mount: false, ..PLAIN };
    compare(&live, "not mounted", both, &zfs_send(&["-R", &s2]), unmounted);
    same("zfs send -R s2 | zfs receive -u");

    fresh();
    let overrides = Settings {
        set: &[("compression", "gzip"), ("user:z", "new")],
        exclude: &["atime", "user:x"],
        ..PLAIN
    };
    compare(&live, "overrides", both, &zfs_send(&["-R", &s2]), overrides);
    same("zfs send -R s2 | zfs receive -o compression=gzip -o user:z=new -x atime -x user:x");

    fresh();
    let overrides = Settings {
        set: &[("recordsize", "16384")],
        exclude: &["compression"],
        ..PLAIN
    };
    compare(&live, "overrides", both, &zfs_send(&["-p", &s2]), overrides);
    same("zfs send -p s2 | zfs receive -o recordsize=16384 -x compression");

    fresh();
    let stream = zfs_send(&[&s1]);
    zfs_receive(&format!("{}@mine", cli_top.0), &stream, PLAIN).unwrap();
    ours(&live, &format!("{}@mine", ours_top.0), &stream, PLAIN).unwrap();
    same("zfs send s1 | zfs receive target@mine");

    fresh();
    compare(&live, "replication", both, &zfs_send(&["-R", &s1]), PLAIN);
    let clone_stream = zfs_send(&["-i", &format!("{fs}/child@s1"), &format!("{fs}/clone@s3")]);
    zfs_receive(&format!("{}/copy", cli_top.0), &clone_stream, PLAIN).unwrap();
    ours(&live, &format!("{}/copy", ours_top.0), &clone_stream, PLAIN).unwrap();
    same("zfs send -i child@s1 clone@s3 | zfs receive target/copy, a clone of target/child@s1");

    fresh();
    compare(&live, "full", both, &zfs_send(&[&s1]), PLAIN);
    let child_full = zfs_send(&[&format!("{fs}/child@s1")]);
    let (origin_cli, origin_ours) = (format!("{}@s1", cli_top.0), format!("{}@s1", ours_top.0));
    let as_clone = |origin| Settings {
        origin: Some(origin),
        ..PLAIN
    };
    zfs_receive(&format!("{}/as-clone", cli_top.0), &child_full, as_clone(&origin_cli)).unwrap();
    ours(
        &live,
        &format!("{}/as-clone", ours_top.0),
        &child_full,
        as_clone(&origin_ours),
    )
    .unwrap();
    same("zfs send child@s1 | zfs receive -o origin=target@s1 target/as-clone");
}

#[test]
fn an_incremental_replication_after_renames_destroys_and_a_promote_leaves_the_tree_zfs_receive_f_leaves() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let src = Scratch::create(&live, "recv-tidy-src", &["user:x=one"]);
    let fs = src.0.as_str();
    let name = |rest: &str| format!("{fs}{rest}");
    for child in ["/a", "/a/c", "/b", "/gone", "/gone/deep", "/p"] {
        create_filesystem(&live, &name(child), &[], true);
    }
    fill(&name("/a/c"), "f", 64 << 10, 1);
    fill(&name("/p"), "f", 64 << 10, 2);
    create_snapshot_tree(&live, fs, "s1", &[]);
    let origin = name("/p@s1");
    let clone = name("/q");
    let mut args = CloneSnapshotArgs::new(&origin, &clone);
    args.mount = true;
    live.zfs.clone_snapshot(&args).unwrap();
    fill(&clone, "g", 64 << 10, 3);
    create_snapshots(&live, &[&name("/a@mid"), &name("/b@mid")]);
    create_snapshot_tree(&live, fs, "s2", &[]);
    let (cli_top, ours_top) = tops(&live, "recv-tidy");
    let both = (cli_top.0.as_str(), ours_top.0.as_str());
    compare(&live, "replication", both, &zfs_send(&["-R", &name("@s1")]), PLAIN);
    compare(
        &live,
        "incremental replication",
        both,
        &zfs_send(&["-R", "-I", "@s1", &name("@s2")]),
        FORCED,
    );
    assert_same_tree("the trees before the sender changed", &cli_top.0, &ours_top.0);

    live.zfs
        .rename_resource(&RenameResourceArgs {
            resource: &name("/a/c"),
            to: &name("/b/c"),
            ..RenameResourceArgs::default()
        })
        .unwrap();
    live.zfs
        .rename_snapshot(&RenameSnapshotArgs {
            snapshot: &name("@s1"),
            to: &name("@first"),
            recursive: false,
            no_unmount: false,
        })
        .unwrap();
    live.zfs
        .destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: Snapshots::Named(&[&name("/a@mid")]),
            ..DestroySnapshotsArgs::default()
        })
        .unwrap();
    live.zfs
        .destroy_resource(&DestroyResourceArgs {
            resource: &name("/gone"),
            recursive: true,
            unmount: true,
            ..DestroyResourceArgs::default()
        })
        .unwrap();
    live.zfs.promote_clone(&clone).unwrap();
    create_snapshot_tree(&live, fs, "s3", &[]);
    let second = zfs_send(&["-R", "-I", "@s2", &name("@s3")]);
    let unmounted = Settings { mount: false, ..FORCED };
    compare(&live, "after renames, destroys and a promote", both, &second, unmounted);
    assert_same_tree("zfs send -R -I @s2 s3 | zfs receive -F -u", &cli_top.0, &ours_top.0);
    let top = ours_top.0.as_str();
    for kept in ["/b/c", "@first", "/q@s1"] {
        assert!(exists(&format!("{top}{kept}")), "{kept}");
    }
    for destroyed in ["/a/c", "/a@mid", "/gone", "@s1", "/p@s1"] {
        assert!(!exists(&format!("{top}{destroyed}")), "{destroyed}");
    }
    assert_eq!(
        run("zfs", &["get", "-H", "-o", "value", "origin", &format!("{top}/p")]).trim(),
        format!("{top}/q@s1")
    );
}

#[test]
fn an_encrypted_tree_is_received_raw_or_under_a_new_key_as_zfs_receive_receives_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let key = format!("file:///var/tmp/{}/key", live.pool);
    let encrypted = |name: &str| {
        let mut args = CreateResourceArgs::new(name, NewResource::Filesystem);
        args.encryption = Some(NewEncryption::new(KeyFormat::Passphrase, NewKeySource::Location(&key)));
        args.mount = true;
        live.zfs.create_resource(&args).unwrap();
    };
    let src = target(&live, "recv-enc-src");
    let fs = src.0.as_str();
    encrypted(fs);
    let child = format!("{fs}/c");
    create_filesystem(&live, &child, &[], true);
    encrypted(&format!("{fs}/own"));
    fill(fs, "a", 256 << 10, 1);
    create_snapshot_tree(&live, fs, "s1", &[]);
    fill(&child, "b", 256 << 10, 2);
    create_snapshot_tree(&live, fs, "s2", &[]);
    let (cli_top, ours_top) = tops(&live, "recv-enc");
    let both = (cli_top.0.as_str(), ours_top.0.as_str());
    compare(&live, "raw", both, &zfs_send(&["-w", "-R", &format!("{fs}@s1")]), PLAIN);
    assert_same_tree("zfs send -w -R s1 | zfs receive", &cli_top.0, &ours_top.0);
    let stream = zfs_send(&["-w", "-R", "-I", "@s1", &format!("{fs}@s2")]);
    compare(&live, "raw incremental", both, &stream, FORCED);
    assert_same_tree("zfs send -w -R -I @s1 s2 | zfs receive -F", &cli_top.0, &ours_top.0);

    gone(&cli_top);
    gone(&ours_top);
    let plain = Scratch::create(&live, "recv-enc-plain", &[]);
    fill(&plain.0, "a", 128 << 10, 3);
    create_snapshot_tree(&live, &plain.0, "s1", &[]);
    let stream = zfs_send(&[&format!("{}@s1", plain.0)]);
    let new_key = Settings {
        encryption: Some(NewEncryption::new(KeyFormat::Passphrase, NewKeySource::Location(&key))),
        ..PLAIN
    };
    compare(&live, "new key", both, &stream, new_key);
    assert_same_tree(
        "zfs send s1 | zfs receive -o encryption=on -o keyformat=…",
        &cli_top.0,
        &ours_top.0,
    );

    let parent = format!("{}/enc", live.pool);
    let _ = Command::new("zfs").args(["load-key", &parent]).output();
    let (cli_under, ours_under) = (target(&live, "enc/recv-cli"), target(&live, "enc/recv-ours"));
    zfs_receive(&cli_under.0, &stream, PLAIN).unwrap();
    ours(&live, &ours_under.0, &stream, PLAIN).unwrap();
    assert_same_tree(
        "zfs send s1 | zfs receive beneath an encrypted parent",
        &cli_under.0,
        &ours_under.0,
    );
    assert_eq!(
        run("zfs", &["get", "-H", "-o", "value", "encryptionroot", &ours_under.0]).trim(),
        parent
    );
    gone(&cli_under);
    gone(&ours_under);
    let off = Settings {
        set: &[("encryption", "off")],
        ..PLAIN
    };
    compare(&live, "unencrypted", (&cli_under.0, &ours_under.0), &stream, off);
    assert_same_tree(
        "zfs send s1 | zfs receive -o encryption=off beneath an encrypted parent",
        &cli_under.0,
        &ours_under.0,
    );
}

fn truncated(stream: &[u8]) -> &[u8] {
    &stream[..stream.len() / 2]
}

#[test]
fn a_receive_that_breaks_off_keeps_the_state_zfs_receive_s_keeps_and_resumes_and_aborts_alike() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let src = Scratch::create(&live, "recv-resume-src", &["compression=off"]);
    let fs = src.0.as_str();
    fill(fs, "a", 4 << 20, 1);
    create_snapshot_tree(&live, fs, "s1", &[]);
    fill(fs, "b", 4 << 20, 2);
    create_snapshot_tree(&live, fs, "s2", &[]);
    let (cli_top, ours_top) = tops(&live, "recv-resume");
    let full = zfs_send(&[&format!("{fs}@s1")]);
    let refused = zfs_receive(&cli_top.0, truncated(&full), RESUMABLE).unwrap_err();
    assert!(refused.contains("incomplete stream"), "{refused}");
    let e = ours(&live, &ours_top.0, truncated(&full), RESUMABLE).unwrap_err();
    let token = resume_token(&ours_top.0);
    assert_ne!(token, "-");
    assert_eq!(token, resume_token(&cli_top.0));
    let Error::Replication {
        reason:
            ReplicationError::Incomplete {
                checksum: false,
                resume_token: Some(given),
                ..
            },
        ..
    } = &e
    else {
        panic!("{e:?}")
    };
    assert_eq!(*given, token);
    assert_same_tree("the partial state of a full stream", &cli_top.0, &ours_top.0);

    let resumed = zfs_send(&["-t", &token]);
    zfs_receive(&cli_top.0, &resumed, RESUMABLE).unwrap();
    ours(&live, &ours_top.0, &resumed, RESUMABLE).unwrap();
    assert_same_tree("zfs send -t | zfs receive -s", &cli_top.0, &ours_top.0);

    let incremental = zfs_send(&["-i", "@s1", &format!("{fs}@s2")]);
    zfs_receive(&cli_top.0, truncated(&incremental), RESUMABLE).unwrap_err();
    ours(&live, &ours_top.0, truncated(&incremental), RESUMABLE).unwrap_err();
    assert_eq!(resume_token(&ours_top.0), resume_token(&cli_top.0));
    assert_same_tree("the partial state of an incremental stream", &cli_top.0, &ours_top.0);
    run("zfs", &["receive", "-A", &cli_top.0]);
    live.zfs.abort_resumable_receive(&ours_top.0).unwrap();
    assert_eq!(resume_token(&ours_top.0), "-");
    assert_same_tree("zfs receive -A of a partial incremental", &cli_top.0, &ours_top.0);

    gone(&cli_top);
    gone(&ours_top);
    zfs_receive(&cli_top.0, truncated(&full), RESUMABLE).unwrap_err();
    ours(&live, &ours_top.0, truncated(&full), RESUMABLE).unwrap_err();
    run("zfs", &["receive", "-A", &cli_top.0]);
    live.zfs.abort_resumable_receive(&ours_top.0).unwrap();
    assert!(!exists(&cli_top.0) && !exists(&ours_top.0));
    let e = live.zfs.abort_resumable_receive(&ours_top.0).unwrap_err();
    assert_eq!(e.errno(), Some(Errno::ENOENT), "{e:?}");
}

#[test]
fn a_partial_receive_whose_name_leaves_no_room_for_a_hidden_one_is_aborted_as_zfs_receive_aborts_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let src = Scratch::create(&live, "recv-abort-long-src", &["compression=off"]);
    fill(&src.0, "a", 4 << 20, 1);
    create_snapshot_tree(&live, &src.0, "s1", &[]);
    let full = zfs_send(&[&format!("{}@s1", src.0)]);
    let cli_top = Scratch::create(&live, "recv-abort-long-cli", &[]);
    let ours_top = Scratch::create(&live, "recv-abort-long-ours", &[]);
    let long = |top: &str| format!("{top}/{}", "x".repeat(251 - top.len()));
    let (cli_long, ours_long) = (long(&cli_top.0), long(&ours_top.0));
    assert_eq!(ours_long.len() + "@s1".len(), 255);
    let refused = zfs_receive(&cli_long, truncated(&full), RESUMABLE).unwrap_err();
    assert!(refused.contains("incomplete stream"), "{refused}");
    let e = ours(&live, &ours_long, truncated(&full), RESUMABLE).unwrap_err();
    assert!(
        matches!(
            &e,
            Error::Replication {
                reason: ReplicationError::Incomplete {
                    resume_token: Some(_),
                    ..
                },
                ..
            }
        ),
        "{e:?}"
    );
    run("zfs", &["receive", "-A", &cli_long]);
    live.zfs.abort_resumable_receive(&ours_long).unwrap();
    assert!(!exists(&cli_long) && !exists(&ours_long));
}

#[test]
fn an_aborted_receive_leaves_a_mount_point_the_stream_set_and_a_locked_one_as_zfs_receive_a_leaves_them() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let holder = Scratch::create(&live, "recv-abort-points", &[]);
    let base = holder.mount_point().display().to_string();
    let planted = format!("{base}/planted");
    let altroot = run("zpool", &["get", "-H", "-o", "value", "altroot", &live.pool])
        .trim()
        .to_owned();
    let altroot = if altroot == "-" { String::new() } else { altroot };
    let src = Scratch::create(
        &live,
        "recv-abort-points-src",
        &[
            "compression=off",
            &format!("mountpoint={}", planted.strip_prefix(&altroot).unwrap()),
        ],
    );
    fill(&src.0, "a", 4 << 20, 1);
    create_snapshot_tree(&live, &src.0, "s1", &[]);
    live.zfs
        .unmount_resource(&UnmountResourceArgs {
            resource: &src.0,
            ..UnmountResourceArgs::default()
        })
        .unwrap();
    assert!(Path::new(&planted).is_dir());
    let snapshot = format!("{}@s1", src.0);
    let with_props = zfs_send(&["-p", &snapshot]);
    let plain = zfs_send(&[&snapshot]);
    let named = |name: &str, side: &str| format!("{}/{name}-{side}", holder.0);
    for side in ["cli", "ours"] {
        let locked = format!("{base}/locked-{side}");
        std::fs::create_dir(&locked).unwrap();
        run("chattr", &["+i", &locked]);
        for (name, stream) in [("stream", &with_props), ("locked", &plain)] {
            let target = named(name, side);
            if side == "cli" {
                zfs_receive(&target, truncated(stream), RESUMABLE).unwrap_err();
            } else {
                ours(&live, &target, truncated(stream), RESUMABLE).unwrap_err();
            }
            assert_ne!(resume_token(&target), "-", "{target}");
        }
        let got = run(
            "zfs",
            &["get", "-H", "-o", "value,source", "mountpoint", &named("stream", side)],
        );
        assert_eq!(got.trim(), format!("{planted}\treceived"), "{side}");
    }
    for side in ["cli", "ours"] {
        for name in ["stream", "locked"] {
            let target = named(name, side);
            if side == "cli" {
                run("zfs", &["receive", "-A", &target]);
            } else {
                live.zfs.abort_resumable_receive(&target).unwrap();
            }
            assert!(!exists(&target), "{target}");
        }
    }
    assert!(Path::new(&planted).is_dir());
    for side in ["cli", "ours"] {
        assert!(immutable(&format!("{base}/locked-{side}")), "{side}");
    }
}

struct Refusal<'a> {
    what: &'a str,
    setup: &'a dyn Fn(&str),
    stream: &'a [u8],
    force: bool,
    said: &'a str,
    expected: fn(&ReplicationError, &str) -> bool,
}

#[test]
fn a_receive_zfs_receive_refuses_is_refused_for_the_reason_it_gives() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let src = Scratch::create(&live, "recv-refuse-src", &[]);
    let fs = src.0.as_str();
    fill(fs, "a", 64 << 10, 1);
    create_snapshot_tree(&live, fs, "s1", &[]);
    fill(fs, "b", 4 << 20, 2);
    create_snapshot_tree(&live, fs, "s2", &[]);
    create_snapshot_tree(&live, fs, "s3", &[]);
    let key = format!("file:///var/tmp/{}/key", live.pool);
    let encrypted = |name: &str| {
        let mut args = CreateResourceArgs::new(name, NewResource::Filesystem);
        args.encryption = Some(NewEncryption::new(KeyFormat::Passphrase, NewKeySource::Location(&key)));
        live.zfs.create_resource(&args).unwrap();
    };
    let enc = target(&live, "recv-refuse-enc");
    encrypted(&enc.0);
    create_snapshot_tree(&live, &enc.0, "s1", &[]);
    create_snapshot_tree(&live, &enc.0, "s2", &[]);
    let (cli_top, ours_top) = tops(&live, "recv-refuse");
    let full = zfs_send(&[&format!("{fs}@s1")]);
    let from_s1 = zfs_send(&["-i", "@s1", &format!("{fs}@s2")]);
    let from_s2 = zfs_send(&["-i", "@s2", &format!("{fs}@s3")]);
    let raw_from_s1 = zfs_send(&["-w", "-i", "@s1", &format!("{}@s2", enc.0)]);
    let received = |top: &str| {
        ours(&live, top, &full, PLAIN).unwrap();
    };
    let cases = [
        Refusal {
            what: "an incremental stream into nothing",
            setup: &|_| {},
            stream: &from_s1,
            force: false,
            said: "does not exist",
            expected: |r, t| matches!(r, ReplicationError::NoDestination(n) if n == t),
        },
        Refusal {
            what: "a full stream over a filesystem",
            setup: &|top| create_filesystem(&live, top, &[], false),
            stream: &full,
            force: false,
            said: "must specify -F to overwrite it",
            expected: |r, t| matches!(r, ReplicationError::NeedsForce(n) if n == t),
        },
        Refusal {
            what: "a full stream forced over a filesystem with snapshots",
            setup: &|top| {
                create_filesystem(&live, top, &[], false);
                create_snapshots(&live, &[&format!("{top}@x")]);
            },
            stream: &full,
            force: true,
            said: "must destroy them to overwrite it",
            expected: |r, t| matches!(r, ReplicationError::HasSnapshots(n) if *n == format!("{t}@x")),
        },
        Refusal {
            what: "an incremental stream of a snapshot the target has under another GUID",
            setup: &|top| {
                received(top);
                create_snapshots(&live, &[&format!("{top}@s2")]);
            },
            stream: &from_s1,
            force: false,
            said: "destination already exists",
            expected: |r, t| matches!(r, ReplicationError::Exists(n) if *n == format!("{t}@s2")),
        },
        Refusal {
            what: "an incremental stream from a snapshot the target lacks",
            setup: &received,
            stream: &from_s2,
            force: false,
            said: "does not\nmatch incremental source",
            expected: |r, t| matches!(r, ReplicationError::SourceMismatch(n) if n == t),
        },
        Refusal {
            what: "an incremental stream into a target changed since its snapshot",
            setup: &|top| {
                received(top);
                std::fs::write(mountpoint(top).join("changed"), b"x").unwrap();
                live.zfs.sync_pool(&live.pool).unwrap();
            },
            stream: &from_s1,
            force: false,
            said: "has been modified",
            expected: |r, t| matches!(r, ReplicationError::Modified(n) if n == t),
        },
        Refusal {
            what: "an incremental stream into a target with the partial state of another",
            setup: &|top| {
                received(top);
                zfs_receive(top, truncated(&from_s1), RESUMABLE).unwrap_err();
                assert_ne!(resume_token(top), "-");
            },
            stream: &from_s1,
            force: false,
            said: "contains partially-complete state from \"zfs receive -s\"",
            expected: |r, t| matches!(r, ReplicationError::PartiallyComplete(n) if n == t),
        },
        Refusal {
            what: "a raw incremental stream into a filesystem that is not encrypted",
            setup: &received,
            stream: &raw_from_s1,
            force: false,
            said: "cannot perform raw receive on top of existing unencrypted dataset",
            expected: |r, t| matches!(r, ReplicationError::RawOverUnencrypted(n) if n == t),
        },
        Refusal {
            what: "a full stream forced over an encrypted filesystem",
            setup: &|top| encrypted(top),
            stream: &full,
            force: true,
            said: "zfs receive -F cannot be used to destroy an encrypted filesystem",
            expected: |r, t| matches!(r, ReplicationError::ForceOverEncrypted(n) if n == t),
        },
    ];
    for case in cases {
        let what = case.what;
        gone(&cli_top);
        gone(&ours_top);
        (case.setup)(&cli_top.0);
        (case.setup)(&ours_top.0);
        let settings = Settings {
            force: case.force,
            ..PLAIN
        };
        let message = zfs_receive(&cli_top.0, case.stream, settings).expect_err(what);
        assert!(message.contains(case.said), "{what}: {message}");
        let e = ours(&live, &ours_top.0, case.stream, settings).expect_err(what);
        let Error::Replication { reason, .. } = &e else {
            panic!("{what}: {e:?}")
        };
        assert!((case.expected)(reason, &ours_top.0), "{what}: {reason:?}");
    }
}

#[test]
fn a_user_without_permission_to_receive_is_refused_with_eperm_and_nothing_is_made() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let mut record = vec![0u8; 312];
    record[8..16].copy_from_slice(&0x2_f5ba_cbac_u64.to_le_bytes());
    record[16..24].copy_from_slice(&1u64.to_le_bytes());
    record[32..36].copy_from_slice(&2u32.to_le_bytes());
    record[40..48].copy_from_slice(&0x1234u64.to_le_bytes());
    record[56..63].copy_from_slice(b"x/y@s1\0");
    let target = format!("{}/recv-eperm", live.pool);
    let e = ours(&live, &target, &record, PLAIN).unwrap_err();
    assert_eq!(e.errno(), Some(Errno::EPERM), "{e:?}");
    assert!(
        Command::new("zfs")
            .args(["list", &target])
            .output()
            .unwrap()
            .status
            .code()
            != Some(0)
    );
}

const LOCAL_REPLICATE: &str = r#"
import json, sys, truenas_pylibzfs as z
args = json.loads(sys.argv[1])
resource = args.pop("resource", None)
if resource is None:
    z.lzc.local_replicate(**args)
else:
    z.open_handle().open_resource(name=resource).local_replicate(**args)
"#;

fn replication_line(live: &Live, top: &str) -> String {
    let line = live
        .zfs
        .pool_history(&PoolHistoryArgs {
            pool: &live.pool,
            ..PoolHistoryArgs::default()
        })
        .unwrap()
        .filter_map(|record| record.unwrap().command)
        .filter(|command| command.contains(" | zfs receive") && command.contains(&format!(" {top}")))
        .last()
        .unwrap_or_else(|| panic!("nothing was replicated into {top}"));
    line[line.find("zfs send").unwrap()..].replace(top, "TOP")
}

fn replicated(live: &Live, args: &LocalReplicateArgs<'_>) -> (Result<ReceiveSummary, Error>, Vec<SendStatus>) {
    let progress = SendProgress::new();
    polled(&live.zfs, &progress, || {
        let mut args = args.clone();
        args.progress = Some(&progress);
        live.zfs.local_replicate(&args)
    })
}

fn assert_progress(what: &str, seen: &[SendStatus], total: usize) {
    assert!(!seen.is_empty(), "{what}: no progress was seen");
    for pair in seen.windows(2) {
        assert!(pair[0].stream_index <= pair[1].stream_index, "{what}: {pair:?}");
        if pair[0].stream_index == pair[1].stream_index {
            assert_eq!(pair[0].snapshot, pair[1].snapshot, "{what}");
            assert!(
                pair[0].bytes <= pair[1].bytes && pair[0].blocks <= pair[1].blocks,
                "{what}: {pair:?}"
            );
        }
    }
    let mut last: BTreeMap<usize, u64> = BTreeMap::new();
    for status in seen {
        last.insert(status.stream_index, status.bytes);
    }
    assert!(
        last.values().sum::<u64>() <= total as u64,
        "{what}: {last:?} of {total}"
    );
}

#[test]
fn a_local_replication_leaves_the_tree_and_history_line_truenas_pylibzfs_local_replicate_leaves() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let src = source(&live, "lr-src");
    let fs = src.0.as_str();
    let (theirs, ours) = (target(&live, "lr-py"), target(&live, "lr-ours"));
    let (s1, s3) = (format!("{fs}@s1"), format!("{fs}@s3"));
    let tree = |snapshot, from| SendStream {
        snapshot,
        from_name: from,
        intermediates: from.is_some(),
        replicate: true,
        properties: true,
        ..SendStream::default()
    };
    let steps = [
        (
            "a recursive replication",
            format!(r#"{{"resource": "{fs}", "tosnap": "s1", "dest": "{}"}}"#, theirs.0),
            tree(&s1, None),
            false,
            vec!["-R", "-p", s1.as_str()],
        ),
        (
            "an incremental one with the snapshots between",
            format!(
                concat!(
                    r#"{{"resource": "{fs}", "fromsnap": "s1", "tosnap": "s3", "#,
                    r#""include_intermediates": true, "force": true, "dest": "{}"}}"#
                ),
                theirs.0,
                fs = fs,
            ),
            tree(&s3, Some(&s1)),
            true,
            vec!["-R", "-p", "-I", s1.as_str(), s3.as_str()],
        ),
    ];
    for (what, keywords, stream, force, cli) in steps {
        if pylibzfs(LOCAL_REPLICATE, &[&keywords], &[]).is_none() {
            return;
        }
        let mut args = LocalReplicateArgs::new(LocalStream::New(stream), &ours.0);
        args.force = force;
        let (result, seen) = replicated(&live, &args);
        let summary = result.unwrap_or_else(|e| panic!("{what}: {e:?}"));
        assert!(summary.not_mounted.is_empty(), "{what}: {:?}", summary.not_mounted);
        assert_same_tree(what, &theirs.0, &ours.0);
        assert_eq!(
            replication_line(&live, &ours.0),
            replication_line(&live, &theirs.0),
            "{what}"
        );
        assert_progress(what, &seen, zfs_send(&cli).len());
    }

    let child = format!("{fs}/child@s3");
    let (theirs, ours) = (target(&live, "lr-py-one"), target(&live, "lr-ours-one"));
    let keywords = format!(
        r#"{{"source": "{child}", "dest": "{}@s3", "send_flags": 7, "props": {{"compression": "zstd"}}}}"#,
        theirs.0
    );
    pylibzfs(LOCAL_REPLICATE, &[&keywords], &[]).unwrap();
    let snapshot = format!("{}@s3", ours.0);
    let mut args = LocalReplicateArgs::new(
        LocalStream::New(SendStream {
            snapshot: &child,
            large_blocks: true,
            embed_data: true,
            compressed: true,
            ..SendStream::default()
        }),
        &snapshot,
    );
    args.mount = false;
    args.set("compression", "zstd").unwrap();
    live.zfs.local_replicate(&args).unwrap();
    assert_same_tree("a snapshot with properties set", &theirs.0, &ours.0);
    assert_eq!(replication_line(&live, &ours.0), replication_line(&live, &theirs.0));

    let (theirs, ours) = (target(&live, "lr-py-resumed"), target(&live, "lr-ours-resumed"));
    let full = zfs_send(&[&s3]);
    for top in [&theirs.0, &ours.0] {
        zfs_receive(top, truncated(&full), RESUMABLE).unwrap_err();
    }
    let token = resume_token(&ours.0);
    assert_eq!(token, resume_token(&theirs.0));
    let keywords = format!(
        r#"{{"source": "{s3}", "dest": "{}@s3", "resume_token": "{token}", "resumable": true}}"#,
        theirs.0
    );
    pylibzfs(LOCAL_REPLICATE, &[&keywords], &[]).unwrap();
    let mut args = LocalReplicateArgs::new(
        LocalStream::Resumed(ResumeStream {
            token: &token,
            ..ResumeStream::default()
        }),
        &ours.0,
    );
    args.resumable = true;
    args.mount = false;
    let (result, seen) = replicated(&live, &args);
    result.unwrap();
    assert_same_tree("a replication that resumes a receive", &theirs.0, &ours.0);
    assert_eq!(resume_token(&ours.0), "-");
    assert_eq!(
        replication_line(&live, &ours.0),
        format!("zfs send -t {token} | zfs receive -s TOP")
    );
    assert_progress("a resumed replication", &seen, full.len());

    let refused = receive_by_cli(&[&ours.0], &full).unwrap_err();
    assert!(refused.contains("must specify -F to overwrite it"), "{refused}");
    let e = live
        .zfs
        .local_replicate(&LocalReplicateArgs::new(
            LocalStream::New(SendStream {
                snapshot: &s3,
                ..SendStream::default()
            }),
            &ours.0,
        ))
        .unwrap_err();
    assert!(
        matches!(&e, Error::Replication { reason: ReplicationError::NeedsForce(name), .. } if *name == ours.0),
        "{e:?}"
    );
}

#[test]
fn a_user_without_permission_to_replicate_is_refused_with_eperm_and_nothing_is_made() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let target = format!("{}/lr-eperm", live.pool);
    let first = format!("{}/fs@first", live.pool);
    let e = live
        .zfs
        .local_replicate(&LocalReplicateArgs::new(
            LocalStream::New(SendStream {
                snapshot: &first,
                ..SendStream::default()
            }),
            &target,
        ))
        .unwrap_err();
    assert_eq!(e.errno(), Some(Errno::EPERM), "{e:?}");
    assert!(!exists(&target));
}
