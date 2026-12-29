// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::process::Command;

use common::{Live, Scratch, as_root, fixture_pools, live, refused_by, run, zfs_load_key};
use truenas_rlibzfs::{
    CreateResourceArgs, Error, KeyFormat, NameError, NewEncryption, NewKeySource, NewResource, PropertyRefusal,
    ResourceRefusal, Secret, Zfs,
};

const SPACE: &[&str] = &[
    "available",
    "compressratio",
    "logicalreferenced",
    "logicalused",
    "referenced",
    "refcompressratio",
    "used",
    "usedbychildren",
    "usedbydataset",
    "usedbyrefreservation",
    "usedbysnapshots",
    "written",
];
const IDENTITY: &[&str] = &["createtxg", "creation", "guid", "name", "objsetid", "snapshots_changed"];

fn props(resource: &str) -> BTreeMap<String, (String, String)> {
    run("zfs", &["get", "-Hp", "-o", "property,value,source", "all", resource])
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let (prop, value, source) = (fields.next()?, fields.next()?, fields.next()?);
            if SPACE.contains(&prop) || IDENTITY.contains(&prop) {
                return None;
            }
            let value = value.replace(resource, "<name>");
            Some((prop.to_owned(), (value, source.to_owned())))
        })
        .collect()
}

fn value(resource: &str, prop: &str) -> String {
    run("zfs", &["get", "-Hp", "-o", "value", prop, resource])
        .trim()
        .to_owned()
}

fn create(zfs: &Zfs, args: &CreateResourceArgs<'_>) {
    zfs.create_resource(args).unwrap();
}

#[test]
fn a_filesystem_created_here_has_the_properties_and_sources_zfs_create_gives_it_and_its_history_line() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let ours = Scratch::named(format!("{}/create-fs-ours", live.pool));
    let cli = Scratch::named(format!("{}/create-fs-cli", live.pool));
    let mut args = CreateResourceArgs::new(&ours.0, NewResource::Filesystem);
    for (prop, value) in [
        ("compression", "zstd"),
        ("atime", "off"),
        ("casesensitivity", "mixed"),
        ("normalization", "formD"),
        ("recordsize", "1048576"),
        ("user:note", "a b"),
    ] {
        match prop {
            "recordsize" => args.set(prop, value.parse::<u64>().unwrap()),
            _ => args.set(prop, value),
        }
        .unwrap();
    }
    create(&live.zfs, &args);
    let options = [
        "compression=zstd",
        "atime=off",
        "casesensitivity=mixed",
        "normalization=formD",
        "recordsize=1M",
        "user:note=a b",
    ];
    let mut cli_args = vec!["create", "-u"];
    for option in &options {
        cli_args.extend(["-o", option]);
    }
    cli_args.push(&cli.0);
    run("zfs", &cli_args);
    assert_eq!(props(&ours.0), props(&cli.0));
    assert_eq!(value(&ours.0, "utf8only"), "on");
    let history = run("zpool", &["history", &live.pool]);
    let json = concat!(
        r#"{"compression":"zstd","atime":"off","casesensitivity":"mixed","normalization":"formD","#,
        r#""recordsize":"1048576","user:note":"a b"}"#,
    );
    let line = format!("truenas-rlibzfs: zfs create {} with properties: {json}", ours.0);
    assert!(history.contains(&line), "{history}");
}

#[test]
fn a_volume_created_here_is_sparse_and_its_auto_reservation_is_what_zfs_create_reserves_on_each_layout() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let size = 16 << 20;
    let layouts = ["", "-raidz", "-draid", "-expand", "-classes"].map(|suffix| format!("{}{suffix}", live.pool));
    let pools = fixture_pools(&live);
    let mut checked = 0;
    for pool in layouts.iter().filter(|pool| pools.contains(pool)) {
        let sparse = Scratch::named(format!("{pool}/create-sparse"));
        let auto = Scratch::named(format!("{pool}/create-auto"));
        let thick = Scratch::named(format!("{pool}/create-thick"));
        let sparse_cli = Scratch::named(format!("{pool}/create-sparse-cli"));
        create(
            &live.zfs,
            &CreateResourceArgs::new(&sparse.0, NewResource::Volume { size }),
        );
        run("zfs", &["create", "-s", "-V", "16M", &sparse_cli.0]);
        assert_eq!(props(&sparse.0), props(&sparse_cli.0), "{pool}");
        assert_eq!(value(&sparse.0, "refreservation"), "0", "{pool}");
        let mut args = CreateResourceArgs::new(&auto.0, NewResource::Volume { size });
        args.set("volblocksize", 8192)
            .unwrap()
            .set("refreservation", "auto")
            .unwrap();
        create(&live.zfs, &args);
        run("zfs", &["create", "-V", "16M", "-o", "volblocksize=8K", &thick.0]);
        let reserved = value(&thick.0, "refreservation");
        assert_ne!(reserved, "0", "{pool}");
        assert_eq!(value(&auto.0, "refreservation"), reserved, "{pool}");
        checked += 1;
    }
    assert!(checked >= 3, "only {checked} layouts");
}

#[test]
fn a_block_size_above_the_pools_largest_is_refused_where_zfs_create_refuses_it_and_one_at_it_is_created() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let largest: u64 = run("zpool", &["get", "-Hpo", "value", "maxblocksize", &live.pool])
        .trim()
        .parse()
        .unwrap();
    let ours = Scratch::named(format!("{}/create-block", live.pool));
    let cli = Scratch::named(format!("{}/create-block-cli", live.pool));
    let at = |size: u64| format!("recordsize={size}");
    let over = Command::new("zfs")
        .args(["create", "-o", &at(2 * largest), &cli.0])
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&over.stderr);
    assert!(!over.status.success() && said.contains("must be power of 2"), "{said}");
    let mut args = CreateResourceArgs::new(&ours.0, NewResource::Filesystem);
    args.set("recordsize", 2 * largest).unwrap();
    match live.zfs.create_resource(&args) {
        Err(Error::PropertyRefused {
            property,
            reason: PropertyRefusal::BlockTooLarge { largest: refused_above },
        }) => assert_eq!((property.as_str(), refused_above), ("recordsize", largest)),
        other => panic!("{other:?}"),
    }
    args.set("recordsize", largest).unwrap();
    create(&live.zfs, &args);
    run("zfs", &["create", "-o", &at(largest), &cli.0]);
    assert_eq!(value(&ours.0, "recordsize"), value(&cli.0, "recordsize"));
}

fn key_file(live: &Live) -> String {
    format!("/var/tmp/{}/create-raw-key", live.pool)
}

#[test]
fn a_new_encryption_root_created_here_takes_the_key_zfs_load_key_makes_and_its_children_take_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let pass = Scratch::named(format!("{}/create-pass", live.pool));
    let passphrase = format!("{}-create-passphrase", live.pool);
    let secret = Secret::new(passphrase.as_bytes()).unwrap();
    let mut args = CreateResourceArgs::new(&pass.0, NewResource::Filesystem);
    args.encryption = Some(NewEncryption::new(KeyFormat::Passphrase, NewKeySource::Key(&secret)));
    create(&live.zfs, &args);
    let child = format!("{}/child", pass.0);
    create(&live.zfs, &CreateResourceArgs::new(&child, NewResource::Filesystem));
    let shown = run(
        "zfs",
        &[
            "get",
            "-H",
            "-o",
            "value",
            "encryption,keyformat,keylocation,pbkdf2iters,encryptionroot",
            &pass.0,
        ],
    );
    assert_eq!(
        shown.lines().collect::<Vec<_>>(),
        ["aes-256-gcm", "passphrase", "prompt", "1300000", pass.0.as_str()]
    );
    assert_eq!(value(&child, "encryptionroot"), pass.0);
    run("zfs", &["unload-key", &pass.0]);
    zfs_load_key(&pass.0, format!("{passphrase}\n").as_bytes());
    assert_eq!(value(&child, "keystatus"), "available");

    let raw = Scratch::named(format!("{}/create-raw", live.pool));
    let path = key_file(&live);
    let key: Vec<u8> = (0..32).map(|i| i * 5 + 1).collect();
    std::fs::write(&path, &key).unwrap();
    let location = format!("file://{path}");
    let mut args = CreateResourceArgs::new(&raw.0, NewResource::Volume { size: 8 << 20 });
    args.encryption = Some(NewEncryption::new(KeyFormat::Raw, NewKeySource::Location(&location)));
    create(&live.zfs, &args);
    assert_eq!(value(&raw.0, "keylocation"), location);
    run("udevadm", &["settle"]);
    run("zfs", &["unload-key", &raw.0]);
    run("zfs", &["load-key", &raw.0]);
    assert_eq!(value(&raw.0, "keystatus"), "available");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn parents_creates_the_missing_ancestors_as_zfs_create_p_does_and_takes_a_taken_name_as_done() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let top = Scratch::named(format!("{}/create-p", live.pool));
    let deep = format!("{}/a/b", top.0);
    let mut args = CreateResourceArgs::new(&deep, NewResource::Filesystem);
    args.parents = true;
    create(&live.zfs, &args);
    create(&live.zfs, &args);
    let tree = run("zfs", &["list", "-H", "-o", "name,type", "-r", &top.0]);
    assert_eq!(
        tree.lines().collect::<Vec<_>>(),
        [
            format!("{}\tfilesystem", top.0),
            format!("{}/a\tfilesystem", top.0),
            format!("{deep}\tfilesystem"),
        ]
    );
}

#[test]
fn a_name_zfs_create_refuses_is_refused_in_its_words_and_nothing_is_made_even_with_parents() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let top = Scratch::named(format!("{}/create-names", live.pool));
    create(&live.zfs, &CreateResourceArgs::new(&top.0, NewResource::Filesystem));
    let base = top.0.as_str();
    let deep = format!("{base}{}", "/d".repeat(50 - base.matches('/').count()));
    let cases = [
        (format!("{base}/a$b"), NameError::InvalidChar('$')),
        (format!("{base}/%new"), NameError::ReservedPercent),
        (format!("{base}/fs@snap"), NameError::UnexpectedSnapshotDelimiter),
        (format!("{base}/fs#mark"), NameError::UnexpectedBookmarkDelimiter),
        (format!("{base}//fs"), NameError::EmptyComponent),
        (format!("{base}/fs/"), NameError::TrailingSlash),
        (format!("{base}/./fs"), NameError::SelfReference),
        (format!("{base}/../fs"), NameError::ParentReference),
        (format!("/{base}/fs"), NameError::LeadingSlash),
        (format!("{base}/{}", "x".repeat(256)), NameError::TooLong),
        (deep, NameError::TooDeep),
    ];
    for (name, why) in &cases {
        let said = refused_by("zfs", &["create", name]);
        assert!(said.contains(&why.to_string()), "zfs create {name}: {said}");
        for kind in [NewResource::Filesystem, NewResource::Volume { size: 8 << 20 }] {
            let mut args = CreateResourceArgs::new(name, kind);
            args.parents = true;
            match live.zfs.create_resource(&args) {
                Err(Error::ResourceRefused {
                    reason: ResourceRefusal::BadName(got),
                    ..
                }) => assert_eq!(got, *why, "{name}"),
                other => panic!("{name}: {other:?}"),
            }
        }
    }
    let tree = run("zfs", &["list", "-H", "-o", "name", "-r", base]);
    assert_eq!(tree.lines().collect::<Vec<_>>(), [base]);
}

#[test]
fn copies_3_is_refused_for_a_new_encrypted_resource_that_zfs_create_would_give_two() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let ours = Scratch::named(format!("{}/create-copies", live.pool));
    let cli = Scratch::named(format!("{}/create-copies-cli", live.pool));
    let passphrase = format!("{}-copies-passphrase", live.pool);
    let path = format!("/var/tmp/{}/create-copies-key", live.pool);
    std::fs::write(&path, format!("{passphrase}\n")).unwrap();
    let location = format!("keylocation=file://{path}");
    run(
        "zfs",
        &[
            "create",
            "-o",
            "encryption=on",
            "-o",
            "keyformat=passphrase",
            "-o",
            &location,
            "-o",
            "copies=3",
            &cli.0,
        ],
    );
    assert_eq!(value(&cli.0, "copies"), "3");
    let secret = Secret::new(passphrase.as_bytes()).unwrap();
    let mut args = CreateResourceArgs::new(&ours.0, NewResource::Filesystem);
    args.set("copies", 3).unwrap();
    args.encryption = Some(NewEncryption::new(KeyFormat::Passphrase, NewKeySource::Key(&secret)));
    let refusal = PropertyRefusal::BadValue("must be at most 2, since encrypted datasets cannot have 3 copies");
    let refused = |result: Result<(), Error>| match result {
        Err(Error::PropertyRefused { property, reason }) => {
            assert_eq!((property.as_str(), reason), ("copies", refusal.clone()))
        }
        other => panic!("{other:?}"),
    };
    refused(live.zfs.create_resource(&args));
    args.set("copies", 2).unwrap();
    create(&live.zfs, &args);
    let child_name = format!("{}/a/child", ours.0);
    let mut child = CreateResourceArgs::new(&child_name, NewResource::Filesystem);
    child.parents = true;
    child.set("copies", 3).unwrap();
    refused(live.zfs.create_resource(&child));
    let tree = run("zfs", &["list", "-H", "-o", "name", "-r", &ours.0]);
    assert_eq!(tree.lines().collect::<Vec<_>>(), [ours.0.as_str()]);
    let _ = std::fs::remove_file(&path);
}
