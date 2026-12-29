// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::NvValue;

use super::*;
use crate::testing::{fake, name, secret_memory};

fn config() -> NvList {
    let mut config = NvList::new();
    config.push_string("type", "root").unwrap();
    config
}

#[test]
fn a_pool_create_sends_the_config_then_the_props_split_where_zc_nvlist_conf_size_says() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, src, _| {
        let conf = usize::try_from(cmd.zc_nvlist_conf_size).unwrap();
        assert_eq!(cmd.zc_nvlist_conf, src.as_ptr() as u64);
        assert_eq!(cmd.zc_nvlist_src_size as usize, src.len() - conf);
        let props = (conf < src.len()).then(|| NvList::unpack(&src[conf..]).unwrap());
        seen.lock()
            .unwrap()
            .push((ioc, name(cmd), NvList::unpack(&src[..conf]).unwrap(), props));
        Ok(())
    });
    let mut props = NvList::new();
    props.push("feature@async_destroy", 0u64).unwrap();
    props.push(ROOT_DATASET_PROPS, NvValue::Nvlist(NvList::new())).unwrap();
    let key = secret_memory().then(|| {
        let mut key = WrappingKey::zeroed().unwrap();
        key.as_mut_bytes().fill(0x5a);
        key
    });
    let keys: Vec<Option<&WrappingKey>> = [None].into_iter().chain(key.as_ref().map(Some)).collect();
    for key in keys {
        for given in [None, Some(&props)] {
            dev.pool_create(&PoolCreateArgs {
                name: "tank",
                config: &config(),
                props: given,
                key,
            })
            .unwrap();
            let mut expected = given.cloned();
            if let Some(key) = key {
                let mut hidden = NvList::new();
                hidden.push("wkeydata", key.as_bytes().to_vec()).unwrap();
                let mut list = expected.unwrap_or_default();
                list.push("hidden_args", NvValue::Nvlist(hidden)).unwrap();
                expected = Some(list);
            }
            let sent = sent.lock().unwrap().pop().unwrap();
            assert_eq!(sent, (Ioc::PoolCreate, "tank".to_owned(), config(), expected));
        }
    }
}

#[test]
fn a_pool_destroy_logs_its_message_from_zc_history_with_its_nul() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, src, _| {
        let history = (cmd.zc_history != 0).then(|| {
            assert_eq!(cmd.zc_history, src.as_ptr() as u64);
            src.to_vec()
        });
        seen.lock().unwrap().push((ioc, name(cmd), cmd.zc_nvlist_src, history));
        Ok(())
    });
    dev.pool_destroy(&PoolDestroyArgs {
        pool: "tank",
        history: Some("zpool destroy tank"),
    })
    .unwrap();
    dev.pool_destroy(&PoolDestroyArgs {
        pool: "tank",
        history: None,
    })
    .unwrap();
    assert_eq!(
        *sent.lock().unwrap(),
        [
            (
                Ioc::PoolDestroy,
                "tank".to_owned(),
                0,
                Some(b"zpool destroy tank\0".to_vec())
            ),
            (Ioc::PoolDestroy, "tank".to_owned(), 0, None)
        ]
    );
}

#[test]
fn a_pool_destroy_refuses_a_message_with_a_nul_that_would_cut_it_short() {
    let dev = fake(|ioc, _, _, _| panic!("{ioc:?} sent"));
    let bad = PoolDestroyArgs {
        pool: "tank",
        history: Some("a\0b"),
    };
    assert!(matches!(dev.pool_destroy(&bad), Err(Error::BadName(_))));
}

#[test]
fn the_root_dataset_s_properties_go_under_the_name_zfs_ioc_pool_create_looks_up() {
    if let Some(name) = crate::testing::zfs_define("ZPOOL_ROOTFS_PROPS") {
        assert_eq!(name, ROOT_DATASET_PROPS);
    }
}
