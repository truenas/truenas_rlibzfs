// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

use std::collections::BTreeSet;

use truenas_zfs_ioctl::truenas_nvpair::NvList;
use truenas_zfs_ioctl::{
    DatasetListArgs, Errno, Error, ObjsetMask, ObjsetStatsArgs, ObjsetType, PoolGetPropsArgs, SnapshotListArgs,
};

mod common;

use common::{live, run};

fn get(name: &str, prop: &str) -> String {
    run("zfs", &["get", "-Hp", "-o", "value", prop, name])
        .trim_end()
        .to_owned()
}

fn names(args: &[&str]) -> BTreeSet<String> {
    run("zfs", args).lines().map(str::to_owned).collect()
}

fn value<'a>(props: &'a NvList, name: &str) -> &'a NvList {
    props.lookup::<&NvList>(name).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn stats(name: &str, want: ObjsetMask) -> ObjsetStatsArgs<'_> {
    ObjsetStatsArgs { name, want }
}

fn children(parent: &str, want: ObjsetMask) -> DatasetListArgs<'_> {
    DatasetListArgs { parent, want }
}

#[test]
fn the_version_is_the_one_the_zfs_command_reports() {
    let Some(live) = live() else { return };
    let kmod = format!("zfs-kmod-{}", live.dev.version());
    assert!(run("zfs", &["version"]).lines().any(|line| line == kmod), "{kmod}");
}

#[test]
fn pool_configs_hold_the_pool_until_the_generation_moves() {
    let Some(live) = live() else { return };
    let configs = live.dev.pool_configs(0).unwrap().unwrap();
    let config = value(&configs.configs, &live.pool);
    assert_eq!(config.lookup::<&str>("name").unwrap(), live.pool);
    assert_eq!(live.dev.pool_configs(configs.generation).unwrap(), None);
}

#[test]
fn pool_stats_and_props_match_zpool_get() {
    let Some(live) = live() else { return };
    let guid: u64 = run("zpool", &["get", "-Hp", "-o", "value", "guid", &live.pool])
        .trim_end()
        .parse()
        .unwrap();
    let stats = live.dev.pool_stats(&live.pool).unwrap();
    assert_eq!(stats.error, None);
    assert_eq!(stats.config.lookup::<u64>("pool_guid").unwrap(), guid);
    let get = |opt_in| {
        live.dev.pool_get_props(&PoolGetPropsArgs {
            pool: &live.pool,
            opt_in,
        })
    };
    let props = get(&[]).unwrap();
    assert_eq!(value(&props, "guid").lookup::<u64>("value").unwrap(), guid);
    assert!(!props.contains("dedupcached"));
    let props = get(&["dedupcached"]).unwrap();
    assert!(props.contains("dedupcached"));
}

#[test]
fn dataset_stats_match_zfs_get() {
    let Some(live) = live() else { return };
    for name in names(&[
        "list",
        "-H",
        "-o",
        "name",
        "-t",
        "filesystem,volume,snapshot",
        "-r",
        &live.pool,
    ]) {
        let objset = live.dev.objset_stats(&stats(&name, ObjsetMask::empty())).unwrap();
        let stats = objset.stats.clone();
        assert_eq!(objset.name, name);
        assert_eq!(stats.guid.to_string(), get(&name, "guid"), "{name}");
        assert_eq!(stats.creation_txg.to_string(), get(&name, "createtxg"), "{name}");
        let kind = get(&name, "type");
        assert_eq!(stats.is_snapshot, kind == "snapshot", "{name}");
        let volume = kind == "volume" || (kind == "snapshot" && get(&name, "volsize") != "-");
        let expected = if volume {
            ObjsetType::Volume
        } else {
            ObjsetType::Filesystem
        };
        assert_eq!(stats.objset_type, expected, "{name}");
        assert_eq!(
            stats.origin.unwrap_or_else(|| "-".to_owned()),
            get(&name, "origin"),
            "{name}"
        );
        if stats.is_snapshot {
            let clones = get(&name, "clones");
            let count = if clones == "-" || clones.is_empty() {
                0
            } else {
                clones.split(',').count()
            };
            assert_eq!(stats.num_clones, count as u64, "{name}");
        }
        assert_eq!(stats.encrypted, Some(get(&name, "encryption") != "off"), "{name}");
        assert!(!stats.inconsistent && !stats.redacted, "{name}");
    }
}

#[test]
fn dataset_props_match_zfs_get() {
    let Some(live) = live() else { return };
    let name = format!("{}/fs", live.pool);
    let fs = live
        .dev
        .objset_stats(&stats(&name, ObjsetMask::PROPS | ObjsetMask::ZPLPROPS))
        .unwrap();
    assert_eq!(fs.mask(), ObjsetMask::PROPS | ObjsetMask::ZPLPROPS);
    for prop in ["guid", "createtxg", "used", "referenced"] {
        let got = value(fs.props.as_ref().unwrap(), prop).lookup::<u64>("value").unwrap();
        assert_eq!(got.to_string(), get(&name, prop), "{prop}");
    }
    for prop in ["version", "utf8only"] {
        let got = fs.zplprops.as_ref().unwrap().lookup::<u64>(prop).unwrap();
        assert_eq!(
            got.to_string(),
            get(&name, prop).replace("off", "0").replace("on", "1"),
            "{prop}"
        );
    }
    let vol = live
        .dev
        .objset_stats(&stats(&format!("{}/vol", live.pool), ObjsetMask::ZPLPROPS))
        .unwrap();
    assert_eq!(vol.mask(), ObjsetMask::empty());
}

#[test]
fn a_props_list_larger_than_the_first_buffer_arrives_whole() {
    let Some(live) = live() else { return };
    let name = format!("{}/many", live.pool);
    let user = |props: &NvList| {
        props
            .iter()
            .filter(|p| p.name_str().is_some_and(|n| n.starts_with("user:p")))
            .count()
    };
    let objset = live.dev.objset_stats(&stats(&name, ObjsetMask::PROPS)).unwrap();
    assert_eq!(user(objset.props.as_ref().unwrap()), 2000);
    let listed = live
        .dev
        .dataset_list(&children(&live.pool, ObjsetMask::PROPS))
        .unwrap()
        .map(Result::unwrap);
    let many = listed
        .filter(|o| o.name == name)
        .map(|o| user(o.props.as_ref().unwrap()))
        .collect::<Vec<_>>();
    assert_eq!(many, [2000]);
}

#[test]
fn children_match_zfs_list_with_each_part_their_mask_asks_for() {
    let Some(live) = live() else { return };
    let mut expected = names(&[
        "list",
        "-H",
        "-o",
        "name",
        "-t",
        "filesystem,volume",
        "-d",
        "1",
        &live.pool,
    ]);
    expected.remove(&live.pool);
    for want in [
        ObjsetMask::empty(),
        ObjsetMask::PROPS,
        ObjsetMask::ZPLPROPS | ObjsetMask::RECVD_PROPS,
    ] {
        let listed: Vec<_> = live
            .dev
            .dataset_list(&children(&live.pool, want))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let got: Vec<&str> = listed.iter().map(|o| o.name.as_str()).collect();
        assert_eq!(got.len(), expected.len(), "{want:?} {got:?}");
        assert_eq!(
            got.iter().map(|n| n.to_string()).collect::<BTreeSet<_>>(),
            expected,
            "{want:?}"
        );
        for objset in &listed {
            let mut has = ObjsetMask::empty();
            has.set(ObjsetMask::PROPS, want.contains(ObjsetMask::PROPS));
            let filesystem = objset.stats.objset_type == ObjsetType::Filesystem;
            has.set(ObjsetMask::ZPLPROPS, want.contains(ObjsetMask::ZPLPROPS) && filesystem);
            let received = objset.name.ends_with("/recv") || objset.name.ends_with("/recv2");
            has.set(
                ObjsetMask::RECVD_PROPS,
                want.contains(ObjsetMask::RECVD_PROPS) && received,
            );
            assert_eq!(objset.mask(), has, "{}", objset.name);
        }
    }
}

#[test]
fn snapshots_match_zfs_list_within_a_txg_range() {
    let Some(live) = live() else { return };
    let fs = format!("{}/fs", live.pool);
    let (first, second) = (format!("{fs}@first"), format!("{fs}@second"));
    let listed = |min_txg, max_txg| -> BTreeSet<String> {
        let args = SnapshotListArgs {
            dataset: &fs,
            want: ObjsetMask::empty(),
            min_txg,
            max_txg,
        };
        let list = live.dev.snapshot_list(&args).unwrap();
        list.map(|o| o.unwrap().name).collect()
    };
    let all = names(&["list", "-H", "-o", "name", "-t", "snapshot", "-d", "1", &fs]);
    assert_eq!(listed(None, None), all);
    assert_eq!(all, BTreeSet::from([first.clone(), second.clone()]));
    let txg: u64 = get(&second, "createtxg").parse().unwrap();
    assert_eq!(listed(Some(txg), None), BTreeSet::from([second.clone()]));
    assert_eq!(listed(None, Some(txg - 1)), BTreeSet::from([first]));
    let list = live
        .dev
        .snapshot_list(&SnapshotListArgs {
            dataset: &fs,
            want: ObjsetMask::PROPS | ObjsetMask::ZPLPROPS,
            ..Default::default()
        })
        .unwrap();
    let masks: Vec<ObjsetMask> = list.map(|o| o.unwrap().mask()).collect();
    assert_eq!(masks, [ObjsetMask::PROPS | ObjsetMask::ZPLPROPS; 2]);
}

#[test]
fn only_a_received_dataset_has_received_props() {
    let Some(live) = live() else { return };
    let received = live
        .dev
        .objset_stats(&stats(&format!("{}/recv", live.pool), ObjsetMask::RECVD_PROPS))
        .unwrap();
    let sent = value(received.recvd_props.as_ref().unwrap(), "user:sent");
    assert_eq!(sent.lookup::<&str>("value").unwrap(), "yes");
    let local = live
        .dev
        .objset_stats(&stats(&format!("{}/fs", live.pool), ObjsetMask::RECVD_PROPS))
        .unwrap();
    assert_eq!((local.mask(), local.recvd_props), (ObjsetMask::empty(), None));
}

#[test]
fn a_missing_dataset_or_pool_is_enoent() {
    let Some(live) = live() else { return };
    let missing = live
        .dev
        .objset_stats(&stats(&format!("{}/missing", live.pool), ObjsetMask::all()));
    assert!(
        matches!(
            missing,
            Err(Error::Failed {
                errno: Errno::ENOENT,
                ..
            })
        ),
        "{missing:?}"
    );
    let missing = live.dev.pool_stats(&format!("{}missing", live.pool));
    assert!(
        matches!(
            missing,
            Err(Error::Failed {
                errno: Errno::ENOENT,
                ..
            })
        ),
        "{missing:?}"
    );
}
