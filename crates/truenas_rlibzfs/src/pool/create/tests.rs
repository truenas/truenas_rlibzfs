// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::path::Path;
use std::sync::{Arc, Mutex};

use truenas_nvpair::NvList;
use truenas_ros::secrets::Secret;
use truenas_zfs_ioctl::testing::{in_secret_memory, name, put_nvlist, secret_memory};
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;
use crate::features::every_feature_but;
use crate::pool::import::ExportPoolArgs;
use crate::pool::vdevs::{Device, VdevClass, VdevRefusal, VdevSpec};
use crate::resource::encryption::{KeyFormat, NewKeySource};
use crate::resource::{NameError, mounts};

#[derive(Debug, Default)]
struct Sent {
    ioc: Option<Ioc>,
    name: String,
    config: Option<NvList>,
    props: Option<NvList>,
    secret: bool,
    history: Option<String>,
}

type Log = Arc<Mutex<Vec<Sent>>>;

fn kernel(destroy: Option<Errno>) -> (Zfs, Log) {
    let log = Log::default();
    let seen = Arc::clone(&log);
    let zfs = Zfs::fake_logging(Some("p: "), move |ioc, cmd, src, dst| {
        let mut sent = Sent {
            ioc: Some(ioc),
            name: name(cmd),
            ..Sent::default()
        };
        match ioc {
            Ioc::PoolCreate => {
                let split = usize::try_from(cmd.zc_nvlist_conf_size).unwrap();
                sent.config = Some(NvList::unpack(&src[..split]).unwrap());
                sent.props = (split < src.len()).then(|| NvList::unpack(&src[split..]).unwrap());
                sent.secret = in_secret_memory(src.as_ptr() as usize);
            }
            Ioc::PoolDestroy => {
                sent.history = (cmd.zc_history != 0).then(|| {
                    let text = src.strip_suffix(b"\0").unwrap();
                    String::from_utf8(text.to_vec()).unwrap()
                });
            }
            Ioc::LogHistory => {
                let message = NvList::unpack(src).unwrap();
                sent.history = Some(message.lookup::<&str>("message").unwrap().to_owned());
            }
            _ => {}
        }
        seen.lock().unwrap().push(sent);
        match ioc {
            Ioc::PoolDestroy => destroy.map_or(Ok(()), Err),
            Ioc::LogHistory => put_nvlist(cmd, dst, &NvList::new()),
            _ => Ok(()),
        }
    });
    (zfs, log)
}

fn mirror() -> PoolVdevs<'static> {
    PoolVdevs {
        storage: vec![VdevSpec::Mirror(vec![Device::File("/f0"), Device::File("/f1")])],
        ..PoolVdevs::default()
    }
}

fn features_sent(props: &NvList) -> Vec<&str> {
    props
        .iter()
        .filter_map(|pair| pair.name_str()?.strip_prefix("feature@"))
        .collect()
}

fn index(prop: ZfsProp, value: &str) -> u64 {
    prop.desc().index_value(value).unwrap()
}

fn refusal(result: Result<impl std::fmt::Debug, Error>) -> String {
    match result {
        Err(e @ (Error::PoolRefused { .. } | Error::PropertyRefused { .. })) => e.to_string(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_pool_is_created_with_its_vdevs_each_supported_feature_its_properties_and_its_roots_then_logged() {
    let (zfs, log) = kernel(None);
    let mut args = CreatePoolArgs::new("tank", mirror());
    args.set("ashift", 12)
        .unwrap()
        .set("altroot", "/mnt")
        .unwrap()
        .set("org.example:shelf", "a")
        .unwrap()
        .feature("async_destroy", false)
        .unwrap()
        .set_root_dataset("compression", "lz4")
        .unwrap()
        .set_root_dataset("normalization", "formD")
        .unwrap();
    zfs.create_pool(&args).unwrap();
    let log = log.lock().unwrap();
    assert_eq!(
        log.iter().map(|sent| sent.ioc.unwrap()).collect::<Vec<_>>(),
        [Ioc::PoolCreate, Ioc::LogHistory]
    );
    assert_eq!(log[0].name, "tank");
    assert_eq!(log[0].config.as_ref(), Some(&new_vdev_tree(&args.vdevs, 12)));
    let props = log[0].props.as_ref().unwrap();
    assert_eq!(features_sent(props), every_feature_but(&["async_destroy"]));
    assert!(
        props
            .iter()
            .filter(|pair| features_sent_one(pair))
            .all(|pair| *pair.value() == NvValue::Uint64(0))
    );
    let others: Vec<&str> = props
        .iter()
        .filter(|pair| !features_sent_one(pair))
        .filter_map(|pair| pair.name_str())
        .collect();
    assert_eq!(others, ["ashift", "altroot", "org.example:shelf", ROOT_DATASET_PROPS]);
    assert_eq!(props.lookup::<u64>("ashift").unwrap(), 12);
    assert_eq!(props.lookup::<&str>("altroot").unwrap(), "/mnt");
    let root: &NvList = props.lookup(ROOT_DATASET_PROPS).unwrap();
    let mut expected = NvList::new();
    expected
        .push("compression", index(ZfsProp::Compression, "lz4"))
        .unwrap();
    expected
        .push("normalization", index(ZfsProp::Normalize, "formD"))
        .unwrap();
    expected.push("utf8only", 1u64).unwrap();
    assert_eq!(*root, expected);
    assert_eq!(log[1].history.as_deref(), Some("p: zpool create tank"));
}

fn features_sent_one(pair: &truenas_nvpair::NvPair) -> bool {
    pair.name_str().is_some_and(|name| name.starts_with("feature@"))
}

#[test]
fn a_pool_with_nothing_of_its_own_but_vdevs_sends_its_features_alone_and_no_root_dataset_list() {
    let (zfs, log) = kernel(None);
    zfs.create_pool(&CreatePoolArgs::new("tank", mirror())).unwrap();
    let log = log.lock().unwrap();
    let props = log[0].props.as_ref().unwrap();
    assert_eq!(features_sent(props), every_feature_but(&[]));
    assert_eq!(props.len(), features().len());
    let config = log[0].config.as_ref().unwrap();
    assert_eq!(*config, new_vdev_tree(&mirror(), 0));
}

#[test]
fn a_feature_that_the_loaded_module_lacks_is_not_enabled_in_a_new_pool() {
    let (mut zfs, log) = kernel(None);
    let _module = zfs.support_only("hole_birth");
    zfs.create_pool(&CreatePoolArgs::new("tank", mirror())).unwrap();
    let log = log.lock().unwrap();
    assert_eq!(features_sent(log[0].props.as_ref().unwrap()), ["hole_birth"]);
}

#[test]
fn a_version_enables_no_feature_and_a_legacy_compatibility_only_those_named_as_zpool_create_enables_them() {
    let (zfs, log) = kernel(None);
    let mut args = CreatePoolArgs::new("tank", mirror());
    args.set("version", 28).unwrap();
    zfs.create_pool(&args).unwrap();
    args.feature("lz4_compress", true).unwrap();
    assert!(refusal(zfs.create_pool(&args)).contains("feature@lz4_compress"));
    args.feature("lz4_compress", false).unwrap();
    args.set("compatibility", "off").unwrap();
    assert!(refusal(zfs.create_pool(&args)).contains("must be legacy in a pool given a version"));
    args.set("compatibility", "legacy").unwrap();
    zfs.create_pool(&args).unwrap();
    let mut args = CreatePoolArgs::new("tank", mirror());
    args.set("compatibility", "legacy").unwrap();
    zfs.create_pool(&args).unwrap();
    args.feature("lz4_compress", true).unwrap();
    zfs.create_pool(&args).unwrap();
    let log = log.lock().unwrap();
    let sent: Vec<Vec<&str>> = log
        .iter()
        .filter_map(|sent| sent.props.as_ref())
        .map(features_sent)
        .collect();
    assert_eq!(sent, [vec![], vec![], vec![], vec!["lz4_compress"]]);
    for version in [1, 28] {
        CreatePoolArgs::new("tank", mirror()).set("version", version).unwrap();
    }
    for version in [0, 29, 5000] {
        let mut args = CreatePoolArgs::new("tank", mirror());
        assert!(
            refusal(args.set("version", version)).contains("must be from 1 to 28"),
            "{version}"
        );
    }
}

#[test]
fn what_libzfs_and_truenas_pylibzfs_refuse_for_a_new_pool_is_refused_before_anything_is_sent() {
    let (zfs, log) = kernel(None);
    let long = "t".repeat(240);
    for (name, why) in [
        ("1tank", NameError::NoLetter),
        ("", NameError::NoLetter),
        ("mirror", NameError::Reserved),
        ("mirrored", NameError::Reserved),
        ("raidz9", NameError::Reserved),
        ("draid", NameError::Reserved),
        ("spares", NameError::Reserved),
        ("log", NameError::Reserved),
        ("ta%nk", NameError::InvalidChar('%')),
        ("tank/fs", NameError::InvalidChar('/')),
        (long.as_str(), NameError::TooLong),
    ] {
        let args = CreatePoolArgs::new(name, PoolVdevs::default());
        match zfs.create_pool(&args) {
            Err(Error::PoolRefused {
                reason: PoolRefusal::BadName(found),
                ..
            }) => assert_eq!(found, why, "{name:?}"),
            other => panic!("{name:?}: {other:?}"),
        }
    }
    for name in ["logs", "tank", "t", &long[..239]] {
        assert!(
            zfs.create_pool(&CreatePoolArgs::new(name, mirror())).is_ok(),
            "{name:?}"
        );
    }
    log.lock().unwrap().clear();
    let mut args = CreatePoolArgs::new("tank", mirror());
    assert_eq!(
        refusal(args.set("readonly", "on")),
        "property \"readonly\" can be set only at import"
    );
    assert!(refusal(args.set("bootfs", "tank/fs")).contains("cannot be set at creation"));
    assert!(refusal(args.set("altroot", "mnt")).contains("must be an absolute path"));
    assert!(refusal(args.set("ashift", 8)).contains("must be 0 or from 9 to 16"));
    assert!(refusal(args.feature("no_such_feature", true)).contains("feature@no_such_feature"));
    assert!(refusal(args.set_root_dataset("volsize", 1)).contains("volsize"));
    args.set_root_dataset("volblocksize", 8192).unwrap();
    assert!(refusal(zfs.create_pool(&args)).contains("volblocksize"));
    let mut args = CreatePoolArgs::new("tank", mirror());
    args.set_root_dataset("encryption", "aes-256-gcm").unwrap();
    assert!(refusal(zfs.create_pool(&args)).contains("needs a key of its own"));
    let mut args = CreatePoolArgs::new("tank", PoolVdevs::default());
    args.set_root_dataset("encryption", "aes-256-gcm").unwrap();
    assert_eq!(
        refusal(zfs.create_pool(&args)),
        "pool \"tank\" needs at least one storage vdev"
    );
    let vdevs = PoolVdevs {
        storage: vec![VdevSpec::Mirror(vec![Device::File("/f0")])],
        ..PoolVdevs::default()
    };
    match zfs.create_pool(&CreatePoolArgs::new("tank", vdevs.clone())) {
        Err(Error::PoolRefused {
            reason:
                PoolRefusal::Vdev {
                    class: VdevClass::Storage,
                    index: 0,
                    reason: VdevRefusal::TooFewDevices { least: 2 },
                },
            ..
        }) => {}
        other => panic!("{other:?}"),
    }
    for vdevs in [
        PoolVdevs {
            special: vec![VdevSpec::Mirror(vec![Device::File("/s0"), Device::File("/s1")])],
            ..mirror()
        },
        PoolVdevs {
            dedup: vec![VdevSpec::Mirror(vec![Device::File("/s0"), Device::File("/s1")])],
            ..mirror()
        },
    ] {
        let class = match vdevs.special.is_empty() {
            true => VdevClass::Dedup,
            false => VdevClass::Special,
        };
        let mut args = CreatePoolArgs::new("tank", vdevs);
        args.dry_run = true;
        zfs.create_pool(&args).unwrap();
        let mut legacy = args.clone();
        legacy.set("version", 28).unwrap();
        args.feature("allocation_classes", false).unwrap();
        for args in [args, legacy] {
            match zfs.create_pool(&args) {
                Err(Error::PoolRefused {
                    reason:
                        PoolRefusal::Vdev {
                            class: refused,
                            index: 0,
                            reason: VdevRefusal::NoAllocationClasses,
                        },
                    ..
                }) => assert_eq!(refused, class),
                other => panic!("{other:?}"),
            }
        }
    }
    let mut forced = CreatePoolArgs::new("tank", vdevs);
    forced.force = true;
    forced.dry_run = true;
    zfs.create_pool(&forced).unwrap();
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn a_dry_run_checks_what_a_create_checks_and_sends_and_logs_nothing() {
    let (zfs, log) = kernel(None);
    let mut args = CreatePoolArgs::new("tank", mirror());
    args.dry_run = true;
    args.set("ashift", 12).unwrap();
    zfs.create_pool(&args).unwrap();
    args.set_root_dataset("encryption", "aes-256-gcm").unwrap();
    assert!(refusal(zfs.create_pool(&args)).contains("needs a key of its own"));
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn an_encrypted_root_needs_the_encryption_feature_and_its_key_reaches_the_kernel_only_in_secret_memory() {
    if !secret_memory() {
        return;
    }
    let (zfs, log) = kernel(None);
    let raw: Vec<u8> = (0..32).collect();
    let secret = Secret::new(&raw).unwrap();
    let mut args = CreatePoolArgs::new("tank", mirror());
    args.encryption = Some(NewEncryption::new(KeyFormat::Raw, NewKeySource::Key(&secret)));
    args.feature("encryption", false).unwrap();
    assert!(refusal(zfs.create_pool(&args)).contains("needs the pool's encryption feature"));
    args.feature("encryption", true).unwrap();
    args.set_root_dataset("copies", 3).unwrap();
    assert!(refusal(zfs.create_pool(&args)).contains("copies"));
    args.set_root_dataset("copies", 2).unwrap();
    assert!(log.lock().unwrap().is_empty());
    zfs.create_pool(&args).unwrap();
    let log = log.lock().unwrap();
    assert!(log[0].secret);
    let props = log[0].props.as_ref().unwrap();
    let root: &NvList = props.lookup(ROOT_DATASET_PROPS).unwrap();
    let names: Vec<&str> = root.iter().filter_map(|pair| pair.name_str()).collect();
    assert_eq!(names, ["copies", "encryption", "keyformat", "keylocation"]);
    assert_eq!(
        root.lookup::<u64>("encryption").unwrap(),
        index(ZfsProp::Encryption, "on")
    );
    assert_eq!(
        root.lookup::<u64>("keyformat").unwrap(),
        index(ZfsProp::Keyformat, "raw")
    );
    assert_eq!(root.lookup::<&str>("keylocation").unwrap(), "prompt");
    let hidden: &NvList = props.lookup("hidden_args").unwrap();
    assert_eq!(hidden.lookup::<&[u8]>("wkeydata").unwrap(), raw.as_slice());
    assert_eq!(log[1].history.as_deref(), Some("p: zpool create tank"));
}

#[test]
fn a_pool_destroy_logs_its_line_with_the_destroy_and_a_missing_pool_is_no_such_pool() {
    let _mounts = mounts::fake::install();
    let (zfs, log) = kernel(None);
    let args = |name| DestroyPoolArgs {
        name,
        ..DestroyPoolArgs::default()
    };
    zfs.destroy_pool(&args("mirror1")).unwrap();
    let silent = Zfs::fake_logging(None, |ioc, _, src, _| {
        assert_eq!((ioc, src.len()), (Ioc::PoolDestroy, 0));
        Ok(())
    });
    silent.destroy_pool(&args("tank")).unwrap();
    {
        let log = log.lock().unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(
            (log[0].ioc, log[0].name.as_str(), log[0].history.as_deref()),
            (Some(Ioc::PoolDestroy), "mirror1", Some("p: zpool destroy mirror1"))
        );
    }
    let (zfs, _) = kernel(Some(Errno::ENOENT));
    assert!(matches!(zfs.destroy_pool(&args("gone")), Err(Error::NoSuchPool(pool)) if pool == "gone"));
    let (zfs, _) = kernel(Some(Errno::EBUSY));
    assert_eq!(zfs.destroy_pool(&args("gone")).unwrap_err().errno(), Some(Errno::EBUSY));
    for (name, why) in [("mirror", NameError::Reserved), ("1tank", NameError::NoLetter)] {
        match zfs.destroy_pool(&args(name)) {
            Err(Error::PoolRefused {
                reason: PoolRefusal::BadName(found),
                ..
            }) => assert_eq!(found, why),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_mounted_pool_is_refused_before_the_kernel_logs_its_destroy_or_export_unless_its_mounts_go_too() {
    let mounts = mounts::fake::install();
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let zfs = Zfs::fake(move |ioc, _, _, _| {
        seen.lock().unwrap().push(ioc);
        match ioc {
            Ioc::PoolDestroy | Ioc::PoolExport => Ok(()),
            _ => Err(Errno::EIO),
        }
    });
    let release = |ioc, unmount| match ioc {
        Ioc::PoolDestroy => zfs.destroy_pool(&DestroyPoolArgs { name: "tank", unmount }),
        _ => zfs.export_pool(&ExportPoolArgs {
            name: "tank",
            unmount,
            force: !unmount,
        }),
    };
    for ioc in [Ioc::PoolDestroy, Ioc::PoolExport] {
        mounts.get().mount_at("tank/fs", "/mnt/tank/fs");
        mounts.get().mount_at("tank/fs@s", "/mnt/tank/fs/.zfs/snapshot/s");
        let refused = release(ioc, false).unwrap_err();
        assert_eq!(refused.errno(), Some(Errno::EBUSY));
        let Error::PoolRefused {
            reason: PoolRefusal::Mounted(points),
            ..
        } = refused
        else {
            panic!("{ioc}: {refused:?}")
        };
        assert_eq!(points, [Path::new("/mnt/tank/fs")]);
        assert!(sent.lock().unwrap().is_empty());
        assert_eq!(mounts.get().points().len(), 2);
        release(ioc, true).unwrap();
        assert!(mounts.get().points().is_empty());
        assert_eq!(std::mem::take(&mut *sent.lock().unwrap()).last(), Some(&ioc));
    }
}
