// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::testing::{put_nvlist, secret_memory};
use truenas_zfs_ioctl::{Errno, Ioc};

use super::material::tests::{DERIVED, KeyFile, PASSPHRASE, SALT, hex, reason};
use super::*;
use crate::resource::DMU_OST_ZFS;
use crate::snapshot::model::prop_entry;
use std::ffi::CString;

type Log = Arc<Mutex<Vec<(Ioc, NvList)>>>;

fn index(prop: ZfsProp, name: &str) -> u64 {
    prop.desc().index_value(name).unwrap()
}

fn encrypted(root: &str, location: &str) -> NvList {
    let mut list = NvList::new();
    let numbers = [
        ("encryption", index(ZfsProp::Encryption, "aes-256-gcm")),
        ("keyformat", index(ZfsProp::Keyformat, "passphrase")),
        ("pbkdf2salt", SALT),
        ("pbkdf2iters", 1000),
        ("keystatus", index(ZfsProp::Keystatus, "unavailable")),
    ];
    for (name, number) in numbers {
        list.push(name, prop_entry(number, None)).unwrap();
    }
    for (name, text, source) in [("encryptionroot", root, None), ("keylocation", location, Some(root))] {
        list.push(name, prop_entry(CString::new(text).unwrap(), source))
            .unwrap();
    }
    list
}

fn kernel(props: NvList, answer: Result<(), Errno>) -> (Zfs, Log) {
    let log = Log::default();
    let seen = Arc::clone(&log);
    let zfs = Zfs::fake(move |ioc, cmd, src, dst| {
        let sent = if src.is_empty() {
            NvList::new()
        } else {
            NvList::unpack(src).unwrap()
        };
        seen.lock().unwrap().push((ioc, sent));
        match ioc {
            Ioc::ObjsetStats => {
                cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
                put_nvlist(cmd, dst, &props)
            }
            Ioc::PoolGetProps => put_nvlist(cmd, dst, &NvList::new()),
            _ => answer,
        }
    });
    (zfs, log)
}

fn sent(log: &Log, ioc: Ioc) -> Vec<NvList> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|(i, _)| *i == ioc)
        .map(|(_, list)| list.clone())
        .collect()
}

fn wkeydata(list: &NvList) -> String {
    let hidden: &NvList = list.lookup("hidden_args").unwrap();
    hex(hidden.lookup::<&[u8]>("wkeydata").unwrap())
}

#[test]
fn a_key_is_made_from_the_resources_own_format_salt_and_iterations() {
    if !secret_memory() {
        return;
    }
    let (zfs, log) = kernel(encrypted("tank/enc", "prompt"), Ok(()));
    let secret = Secret::new(PASSPHRASE).unwrap();
    let args = LoadEncryptionKeyArgs {
        resource: "tank/enc",
        key: KeySource::Key(&secret),
    };
    zfs.load_encryption_key(&args).unwrap();
    let loads = sent(&log, Ioc::LoadKey);
    assert_eq!(loads.len(), 1);
    assert_eq!(wkeydata(&loads[0]), DERIVED);
    assert!(!loads[0].has_boolean("noop"));
}

#[test]
fn checking_a_key_loads_nothing_and_a_wrong_key_is_false_rather_than_an_error() {
    if !secret_memory() {
        return;
    }
    let secret = Secret::new(PASSPHRASE).unwrap();
    let args = LoadEncryptionKeyArgs {
        resource: "tank/enc",
        key: KeySource::Key(&secret),
    };
    for (answer, right) in [(Ok(()), true), (Err(Errno::EACCES), false)] {
        let (zfs, log) = kernel(encrypted("tank/enc", "prompt"), answer);
        assert_eq!(zfs.check_encryption_key(&args).unwrap(), right);
        assert!(sent(&log, Ioc::LoadKey)[0].has_boolean("noop"));
    }
    let (zfs, _) = kernel(encrypted("tank/enc", "prompt"), Err(Errno::EACCES));
    assert_eq!(zfs.load_encryption_key(&args).unwrap_err().errno(), Some(Errno::EACCES));
}

#[test]
fn a_key_loaded_already_is_refused_before_its_file_is_read_or_a_key_made_but_can_still_be_checked() {
    if !secret_memory() {
        return;
    }
    let mut props = encrypted("tank/enc", "file:///nonexistent/key");
    props.remove("keystatus");
    let mut entry = NvList::new();
    entry.push("value", index(ZfsProp::Keystatus, "available")).unwrap();
    props.push("keystatus", NvValue::Nvlist(entry)).unwrap();
    let (zfs, log) = kernel(props, Ok(()));
    let from_file = LoadEncryptionKeyArgs {
        resource: "tank/enc",
        key: KeySource::KeyLocationProperty,
    };
    let e = zfs.load_encryption_key(&from_file).unwrap_err();
    assert!(
        matches!(
            &e,
            Error::KeyRefused {
                reason: KeyRefusal::KeyLoaded,
                ..
            }
        ),
        "{e:?}"
    );
    assert_eq!(e.errno(), Some(Errno::EEXIST));
    assert!(sent(&log, Ioc::LoadKey).is_empty());
    let secret = Secret::new(PASSPHRASE).unwrap();
    let given = LoadEncryptionKeyArgs {
        resource: "tank/enc",
        key: KeySource::Key(&secret),
    };
    assert!(zfs.check_encryption_key(&given).unwrap());
    assert_eq!(wkeydata(&sent(&log, Ioc::LoadKey)[0]), DERIVED);
}

#[test]
fn material_that_cannot_be_a_key_of_the_format_is_not_the_key_and_reaches_no_kernel() {
    if !secret_memory() {
        return;
    }
    let short = Secret::new(&[7u8; 31]).unwrap();
    let digits = Secret::new(b"not hex").unwrap();
    let nul = Secret::new(b"pass\0phrase").unwrap();
    for (format, key) in [("raw", &short), ("hex", &digits), ("passphrase", &nul)] {
        let mut props = encrypted("tank/enc", "prompt");
        props.remove("keyformat");
        let mut entry = NvList::new();
        entry.push("value", index(ZfsProp::Keyformat, format)).unwrap();
        props.push("keyformat", NvValue::Nvlist(entry)).unwrap();
        let (zfs, log) = kernel(props, Ok(()));
        let args = LoadEncryptionKeyArgs {
            resource: "tank/enc",
            key: KeySource::Key(key),
        };
        assert!(!zfs.check_encryption_key(&args).unwrap(), "{format}");
        assert!(sent(&log, Ioc::LoadKey).is_empty(), "{format}");
        assert!(
            matches!(zfs.load_encryption_key(&args), Err(Error::KeyRefused { .. })),
            "{format}"
        );
    }
    let (zfs, _) = kernel(encrypted("tank/enc", "prompt"), Ok(()));
    let args = LoadEncryptionKeyArgs {
        resource: "tank/enc",
        key: KeySource::KeyLocationProperty,
    };
    assert!(matches!(
        zfs.check_encryption_key(&args),
        Err(Error::KeyRefused {
            reason: KeyRefusal::NoKeyGiven,
            ..
        })
    ));
}

#[test]
fn a_key_loads_from_the_file_its_keylocation_names_or_from_one_named_in_its_place() {
    if !secret_memory() {
        return;
    }
    let mut line = PASSPHRASE.to_vec();
    line.push(b'\n');
    let file = KeyFile::new("load", &line);
    let location = file.location();
    for (property, key) in [
        (location.as_str(), KeySource::KeyLocationProperty),
        ("file:///nonexistent/key", KeySource::Location(&location)),
    ] {
        let (zfs, log) = kernel(encrypted("tank/enc", property), Ok(()));
        zfs.load_encryption_key(&LoadEncryptionKeyArgs {
            resource: "tank/enc",
            key,
        })
        .unwrap();
        assert_eq!(wkeydata(&sent(&log, Ioc::LoadKey)[0]), DERIVED, "{property}");
    }
}

#[test]
fn a_key_is_loaded_only_at_an_encryption_root_and_must_be_given_for_keylocation_prompt() {
    let cases = [
        (
            encrypted("tank", "prompt"),
            KeyRefusal::NotEncryptionRoot("tank".to_owned()),
        ),
        (NvList::new(), KeyRefusal::NotEncrypted),
        (encrypted("tank/enc", "prompt"), KeyRefusal::NoKeyGiven),
    ];
    for (props, refusal) in cases {
        let (zfs, log) = kernel(props, Ok(()));
        let args = LoadEncryptionKeyArgs {
            resource: "tank/enc",
            ..Default::default()
        };
        assert_eq!(reason(zfs.load_encryption_key(&args)), refusal);
        assert!(sent(&log, Ioc::LoadKey).is_empty());
    }
}

#[test]
fn the_root_dataset_of_a_pool_is_refused_an_inherited_key_before_the_kernel_is_asked() {
    let (zfs, log) = kernel(encrypted("tank", "prompt"), Ok(()));
    assert_eq!(reason(zfs.inherit_encryption_key("tank")), KeyRefusal::RootDataset);
    assert!(sent(&log, Ioc::ChangeKey).is_empty());
    zfs.inherit_encryption_key("tank/enc").unwrap();
    assert_eq!(sent(&log, Ioc::ChangeKey).len(), 1);
}

#[test]
fn a_new_passphrase_gets_a_fresh_nonzero_salt_the_default_iterations_and_keylocation_prompt() {
    if !secret_memory() {
        return;
    }
    let (zfs, log) = kernel(NvList::new(), Ok(()));
    let secret = Secret::new(PASSPHRASE).unwrap();
    let args = ChangeEncryptionKeyArgs::new("tank/enc", KeyFormat::Passphrase, NewKeySource::Key(&secret));
    for _ in 0..2 {
        zfs.change_encryption_key(&args).unwrap();
    }
    let changes = sent(&log, Ioc::ChangeKey);
    let salts: Vec<u64> = changes
        .iter()
        .map(|change| {
            let props: &NvList = change.lookup("props").unwrap();
            assert_eq!(change.lookup::<u64>("crypt_cmd").unwrap(), 2);
            assert_eq!(
                props.lookup::<u64>("keyformat").unwrap(),
                index(ZfsProp::Keyformat, "passphrase")
            );
            assert_eq!(props.lookup::<&str>("keylocation").unwrap(), "prompt");
            assert_eq!(props.lookup::<u64>("pbkdf2iters").unwrap(), 1_300_000);
            props.lookup::<u64>("pbkdf2salt").unwrap()
        })
        .collect();
    assert!(salts[0] != 0 && salts[1] != 0 && salts[0] != salts[1], "{salts:x?}");
    let expected = material::derive("tank/enc", KeyFormat::Passphrase, PASSPHRASE, salts[1], 1_300_000, true).unwrap();
    assert_eq!(wkeydata(&changes[1]), hex(expected.as_bytes()));
}

#[test]
fn more_iterations_than_a_c_int_holds_are_refused_for_a_new_passphrase_rather_than_cut_to_fewer() {
    if !secret_memory() {
        return;
    }
    let (zfs, log) = kernel(NvList::new(), Ok(()));
    let secret = Secret::new(PASSPHRASE).unwrap();
    let mut args = ChangeEncryptionKeyArgs::new("tank/enc", KeyFormat::Passphrase, NewKeySource::Key(&secret));
    for iterations in [1 << 31, (1 << 32) + NewEncryption::MIN_PBKDF2_ITERATIONS] {
        args.encryption.pbkdf2_iterations = iterations;
        assert_eq!(
            reason(zfs.change_encryption_key(&args)),
            KeyRefusal::TooManyIterations,
            "{iterations}"
        );
    }
    assert!(sent(&log, Ioc::ChangeKey).is_empty());
}

#[test]
fn fewer_iterations_are_refused_and_a_raw_or_hex_key_is_stored_without_salt_or_iterations() {
    if !secret_memory() {
        return;
    }
    let (zfs, log) = kernel(NvList::new(), Ok(()));
    let secret = Secret::new(PASSPHRASE).unwrap();
    let mut args = ChangeEncryptionKeyArgs::new("tank/enc", KeyFormat::Passphrase, NewKeySource::Key(&secret));
    args.encryption.pbkdf2_iterations = NewEncryption::MIN_PBKDF2_ITERATIONS - 1;
    assert_eq!(reason(zfs.change_encryption_key(&args)), KeyRefusal::TooFewIterations);
    assert!(sent(&log, Ioc::ChangeKey).is_empty());
    let raw: Vec<u8> = (0..32u8).collect();
    let raw_secret = Secret::new(&raw).unwrap();
    let file = KeyFile::new("change-hex", hex(&raw).as_bytes());
    let location = file.location();
    for (format, key, stored) in [
        (KeyFormat::Raw, NewKeySource::Key(&raw_secret), "prompt"),
        (KeyFormat::Hex, NewKeySource::Location(&location), location.as_str()),
    ] {
        let mut args = ChangeEncryptionKeyArgs::new("tank/enc", format, key);
        args.encryption.pbkdf2_iterations = 1;
        zfs.change_encryption_key(&args).unwrap();
        let change = sent(&log, Ioc::ChangeKey).pop().unwrap();
        let props: &NvList = change.lookup("props").unwrap();
        let names: Vec<&str> = props.iter().filter_map(|pair| pair.name_str()).collect();
        assert_eq!(names, ["keyformat", "keylocation"], "{format:?}");
        assert_eq!(
            props.lookup::<u64>("keyformat").unwrap(),
            index(ZfsProp::Keyformat, format.name())
        );
        assert_eq!(props.lookup::<&str>("keylocation").unwrap(), stored);
        assert_eq!(wkeydata(&change), hex(&raw), "{format:?}");
    }
}

#[test]
fn encryption_info_names_the_root_and_reports_a_key_location_for_a_root_only() {
    let info = |name: &str, props: NvList| {
        let (zfs, _) = kernel(props, Ok(()));
        let args = crate::ResourceArgs {
            name,
            props: EncryptionInfo::PROPS,
            ..crate::ResourceArgs::default()
        };
        zfs.resource(&args).unwrap().encryption()
    };
    let root = EncryptionInfo {
        encryption_root: "tank/enc".to_owned(),
        is_root: true,
        key_location: Some("prompt".to_owned()),
        key_loaded: false,
    };
    assert_eq!(info("tank/enc", encrypted("tank/enc", "prompt")), Some(root.clone()));
    let child = EncryptionInfo {
        is_root: false,
        key_location: None,
        ..root
    };
    assert_eq!(info("tank/enc/child", encrypted("tank/enc", "none")), Some(child));
    assert_eq!(info("tank/plain", NvList::new()), None);
    let mut off = encrypted("tank/enc", "none");
    let mut entry = NvList::new();
    entry.push("value", index(ZfsProp::Encryption, "off")).unwrap();
    off.add("encryption", NvValue::Nvlist(entry)).unwrap();
    assert_eq!(info("tank/enc/child", off), None);
}
