// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use common::{Live, Scratch, as_root, as_user, create_filesystem, live, run, zfs_load_key};
use truenas_rlibzfs::{
    ChangeEncryptionKeyArgs, EncryptionInfo, Errno, KeyFormat, KeySource, LoadEncryptionKeyArgs, NewKeySource,
    ResourceArgs, Secret,
};

fn values(resource: &str, props: &str) -> Vec<String> {
    run("zfs", &["get", "-H", "-o", "value", props, resource])
        .lines()
        .map(str::to_owned)
        .collect()
}

fn key_location(live: &Live) -> String {
    format!("file:///var/tmp/{}/key", live.pool)
}

fn passphrase(live: &Live) -> String {
    format!("{}-passphrase", live.pool)
}

fn encrypted(live: &Live, name: &str) -> Scratch {
    let location = format!("keylocation={}", key_location(live));
    let props = ["encryption=on", "keyformat=passphrase", &location, "canmount=noauto"];
    Scratch::create_by_cli(live, name, &props)
}

#[test]
fn a_key_set_by_libzfs_loads_from_its_keylocation_or_as_given_and_unloads() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let ds = encrypted(&live, "key-load");
    let load = |key| LoadEncryptionKeyArgs { resource: &ds.0, key };
    live.zfs.unload_encryption_key(&ds.0).unwrap();
    assert_eq!(values(&ds.0, "keystatus"), ["unavailable"]);
    let wrong = Secret::new(b"not the passphrase").unwrap();
    let right = Secret::new(passphrase(&live).as_bytes()).unwrap();
    assert!(
        live.zfs
            .check_encryption_key(&load(KeySource::KeyLocationProperty))
            .unwrap()
    );
    assert!(!live.zfs.check_encryption_key(&load(KeySource::Key(&wrong))).unwrap());
    assert_eq!(values(&ds.0, "keystatus"), ["unavailable"]);
    let err = live.zfs.load_encryption_key(&load(KeySource::Key(&wrong))).unwrap_err();
    assert_eq!(err.errno(), Some(Errno::EACCES));
    live.zfs.load_encryption_key(&load(KeySource::Key(&right))).unwrap();
    assert_eq!(values(&ds.0, "keystatus"), ["available"]);
    let err = live
        .zfs
        .load_encryption_key(&load(KeySource::KeyLocationProperty))
        .unwrap_err();
    assert_eq!(err.errno(), Some(Errno::EEXIST));
    live.zfs.unload_encryption_key(&ds.0).unwrap();
    live.zfs
        .load_encryption_key(&load(KeySource::KeyLocationProperty))
        .unwrap();
    let args = ResourceArgs {
        name: &ds.0,
        props: EncryptionInfo::PROPS,
        ..ResourceArgs::default()
    };
    let info = live.zfs.resource(&args).unwrap().encryption().unwrap();
    let expected = EncryptionInfo {
        encryption_root: ds.0.clone(),
        is_root: true,
        key_location: Some(key_location(&live)),
        key_loaded: true,
    };
    assert_eq!(info, expected);
    assert_eq!(
        values(&ds.0, "encryptionroot,keylocation,keystatus"),
        [ds.0.as_str(), &key_location(&live), "available"]
    );
}

#[test]
fn a_new_passphrase_has_the_default_iterations_and_is_one_zfs_load_key_accepts() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let ds = encrypted(&live, "key-new");
    let secret = Secret::new(b"brand new passphrase").unwrap();
    let args = ChangeEncryptionKeyArgs::new(&ds.0, KeyFormat::Passphrase, NewKeySource::Key(&secret));
    live.zfs.change_encryption_key(&args).unwrap();
    assert_eq!(
        values(&ds.0, "keyformat,keylocation,pbkdf2iters"),
        ["passphrase", "prompt", "1300000"]
    );
    run("zfs", &["unload-key", &ds.0]);
    zfs_load_key(&ds.0, b"brand new passphrase\n");
    assert_eq!(values(&ds.0, "keystatus"), ["available"]);
}

#[test]
fn a_child_given_its_own_key_is_an_encryption_root_until_it_inherits_its_parents() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let parent = encrypted(&live, "key-tree");
    let child = format!("{}/child", parent.0);
    create_filesystem(&live, &child, &["canmount=noauto"], false);
    let raw: Vec<u8> = (0..32u8).map(|i| i.wrapping_mul(37).wrapping_add(200)).collect();
    let digits: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    let file = format!("/var/tmp/{}/key-tree-hex", live.pool);
    std::fs::write(&file, format!("{digits}\n")).unwrap();
    let location = format!("file://{file}");
    let hex = ChangeEncryptionKeyArgs::new(&child, KeyFormat::Hex, NewKeySource::Location(&location));
    live.zfs.change_encryption_key(&hex).unwrap();
    assert_eq!(
        values(&child, "encryptionroot,keyformat,keylocation"),
        [child.as_str(), "hex", &location]
    );
    run("zfs", &["unload-key", &child]);
    run("zfs", &["load-key", &child]);
    let secret = Secret::new(&raw).unwrap();
    let args = ChangeEncryptionKeyArgs::new(&child, KeyFormat::Raw, NewKeySource::Key(&secret));
    live.zfs.change_encryption_key(&args).unwrap();
    assert_eq!(
        values(&child, "encryptionroot,keyformat,keylocation"),
        [child.as_str(), "raw", "prompt"]
    );
    run("zfs", &["unload-key", &child]);
    zfs_load_key(&child, &raw);
    live.zfs.inherit_encryption_key(&child).unwrap();
    assert_eq!(
        values(&child, "encryptionroot,keyformat,keylocation"),
        [parent.0.as_str(), "passphrase", "none"]
    );
    let _ = std::fs::remove_file(&file);
}

#[test]
fn the_key_calls_are_refused_to_a_user_without_the_permission() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let resource = format!("{}/enc", live.pool);
    let secret = Secret::new(passphrase(&live).as_bytes()).unwrap();
    let load = LoadEncryptionKeyArgs {
        resource: &resource,
        key: KeySource::Key(&secret),
    };
    let change = ChangeEncryptionKeyArgs::new(&resource, KeyFormat::Passphrase, NewKeySource::Key(&secret));
    let errors = [
        live.zfs.check_encryption_key(&load).unwrap_err(),
        live.zfs.unload_encryption_key(&resource).unwrap_err(),
        live.zfs.change_encryption_key(&change).unwrap_err(),
        live.zfs.inherit_encryption_key(&resource).unwrap_err(),
    ];
    for err in errors {
        assert_eq!(err.errno(), Some(Errno::EPERM), "{err:?}");
    }
}
