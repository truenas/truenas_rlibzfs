// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use truenas_nvpair::NvValue;

use super::*;
use crate::error::Errno;
use crate::testing::{fake, file_vdev_root, list_of, name, put_nvlist, zfs_define, zfs_source};

fn config() -> NvList {
    list_of(&[
        ("pool_guid", NvValue::Uint64(7)),
        ("vdev_tree", NvValue::Nvlist(file_vdev_root("/d0"))),
    ])
}

fn with_load_info(config: &NvList, value: NvValue) -> NvList {
    let mut config = config.clone();
    config
        .push("load_info", NvValue::Nvlist(list_of(&[("found", value)])))
        .unwrap();
    config
}

fn import(dev: &ZfsDevice, props: Option<&NvList>, flags: ImportFlags) -> Result<NvList, Error> {
    dev.pool_import(&PoolImportArgs {
        name: "tank",
        guid: 7,
        config: &config(),
        props,
        flags,
    })
}

#[test]
fn an_import_sends_the_config_apart_from_the_props_with_the_guid_and_the_flags() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, src, dst| {
        let conf = usize::try_from(cmd.zc_nvlist_conf_size).unwrap();
        assert_eq!(cmd.zc_nvlist_conf, src.as_ptr() as u64);
        assert_eq!(cmd.zc_nvlist_src_size as usize, src.len() - conf);
        let props = (conf < src.len()).then(|| NvList::unpack(&src[conf..]).unwrap());
        assert_eq!(cmd.zc_nvlist_src != 0, props.is_some());
        let config = NvList::unpack(&src[..conf]).unwrap();
        put_nvlist(cmd, dst, &with_load_info(&config, NvValue::Uint64(1)))?;
        let call = (ioc, name(cmd), cmd.zc_guid, cmd.zc_cookie, config, props);
        seen.lock().unwrap().push(call);
        Ok(())
    });
    let props = list_of(&[("readonly", NvValue::Uint64(1))]);
    let found = with_load_info(&config(), NvValue::Uint64(1));
    let flags = ImportFlags::MISSING_LOG | ImportFlags::TEMP_NAME;
    assert_eq!(import(&dev, None, ImportFlags::empty()).unwrap(), found);
    assert_eq!(import(&dev, Some(&props), flags).unwrap(), found);
    let call = |flags, props| (Ioc::PoolImport, "tank".to_owned(), 7, flags, config(), props);
    assert_eq!(*sent.lock().unwrap(), [call(0, None), call(0x14, Some(props))]);
}

#[test]
fn a_failed_import_keeps_the_configuration_that_says_why() {
    let found = with_load_info(&config(), NvValue::Boolean);
    let sent = found.clone();
    let dev = fake(move |_, cmd, _, dst| {
        put_nvlist(cmd, dst, &sent)?;
        Err(Errno::ENXIO)
    });
    match import(&dev, None, ImportFlags::empty()) {
        Err(e @ Error::ImportFailed { .. }) => {
            assert_eq!(e.errno(), Some(Errno::ENXIO));
            assert!(matches!(e, Error::ImportFailed { config, .. } if config == found));
        }
        other => panic!("{other:?}"),
    }
    let refused = fake(|_, _, _, _| Err(Errno::EPERM));
    assert!(matches!(
        import(&refused, None, ImportFlags::empty()),
        Err(Error::Failed {
            ioc: Ioc::PoolImport,
            errno: Errno::EPERM
        })
    ));
}

#[test]
fn an_import_is_sent_once_even_when_its_configuration_does_not_fit() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let dev = fake(move |_, cmd, _, dst| {
        seen.fetch_add(1, Ordering::Relaxed);
        put_nvlist(
            cmd,
            dst,
            &with_load_info(&config(), NvValue::ByteArray(vec![7; dst.len()])),
        )
    });
    let result = import(&dev, None, ImportFlags::empty());
    assert!(matches!(result, Err(Error::BadReply { .. })), "{result:?}");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[test]
fn a_tryimport_is_sent_again_until_the_configuration_it_returns_fits() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let found = with_load_info(&config(), NvValue::ByteArray(vec![7; 2 * LEGACY_DST_SIZE]));
    let returned = found.clone();
    let dev = fake(move |ioc, cmd, src, dst| {
        seen.fetch_add(1, Ordering::Relaxed);
        assert_eq!((ioc, name(cmd).as_str()), (Ioc::PoolTryimport, ""));
        assert_eq!((cmd.zc_nvlist_conf, cmd.zc_nvlist_src), (src.as_ptr() as u64, 0));
        assert_eq!(cmd.zc_nvlist_conf_size as usize, src.len());
        assert_eq!(NvList::unpack(src).unwrap(), config());
        put_nvlist(cmd, dst, &returned)
    });
    assert_eq!(dev.pool_tryimport(&config()).unwrap(), found);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[test]
fn an_export_logs_its_message_from_zc_history_and_tells_force_from_hardforce() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, src, _| {
        let history = (cmd.zc_history != 0).then(|| {
            assert_eq!(cmd.zc_history, src.as_ptr() as u64);
            src.to_vec()
        });
        assert_eq!(cmd.zc_nvlist_src, 0);
        seen.lock()
            .unwrap()
            .push((ioc, name(cmd), cmd.zc_cookie, cmd.zc_guid, history));
        Ok(())
    });
    for (force, hardforce, history) in [(true, false, Some("zpool export")), (false, true, None)] {
        dev.pool_export(&PoolExportArgs {
            pool: "tank",
            force,
            hardforce,
            history,
        })
        .unwrap();
    }
    let call = |force, hardforce, history| (Ioc::PoolExport, "tank".to_owned(), force, hardforce, history);
    assert_eq!(
        *sent.lock().unwrap(),
        [call(1, 0, Some(b"zpool export\0".to_vec())), call(0, 1, None)]
    );
}

#[test]
fn the_import_flags_are_those_of_the_zfs_tree_that_the_kernel_reads() {
    let files = ["spa.c", "spa_config.c", "spa_misc.c", "vdev.c"];
    let sources: Option<Vec<String>> = files
        .map(|file| zfs_source(&format!("module/zfs/{file}")))
        .into_iter()
        .collect();
    let Some(kernel) = sources.map(|sources| sources.concat()) else {
        return;
    };
    for name in [
        "NORMAL",
        "VERBATIM",
        "ANY_HOST",
        "MISSING_LOG",
        "ONLY",
        "TEMP_NAME",
        "SKIP_MMP",
        "LOAD_KEYS",
        "CHECKPOINT",
    ] {
        let define = format!("ZFS_IMPORT_{name}");
        let bits = zfs_define(&define).unwrap();
        let bits = u64::from_str_radix(bits.strip_prefix("0x").unwrap(), 16).unwrap();
        let flag = ImportFlags::from_name(name).map(|flag| flag.bits());
        assert_eq!(flag, kernel.contains(&define).then_some(bits), "{name}");
    }
}
