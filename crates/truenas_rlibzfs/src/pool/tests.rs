// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicUsize, Ordering};

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::testing::{list_of, name, put_nvlist, text};

use super::*;

#[test]
fn a_pool_that_is_gone_by_its_turn_is_skipped_and_other_errors_are_not() {
    let zfs = Zfs::fake(|ioc, cmd, _, dst| match ioc {
        Ioc::PoolConfigs => {
            let mut configs = NvList::new();
            for name in ["a", "b", "c", "d"] {
                configs.push(name, NvList::new()).unwrap();
            }
            cmd.zc_cookie = 1;
            put_nvlist(cmd, dst, &configs)
        }
        Ioc::PoolGetProps => match name(cmd).as_str() {
            "b" => Err(Errno::ENOENT),
            "c" => Err(Errno::EIO),
            _ => put_nvlist(cmd, dst, &NvList::new()),
        },
        _ => panic!("unexpected {ioc}"),
    });
    let got: Vec<Result<String, Option<Errno>>> = zfs
        .pools(&PoolsArgs {
            props: PoolPropSet::ALL,
            want: PoolMask::empty(),
        })
        .unwrap()
        .map(|pool| pool.map(|p| p.name().to_owned()).map_err(|e| e.errno()))
        .collect();
    assert_eq!(got, [Ok("a".to_owned()), Err(Some(Errno::EIO)), Ok("d".to_owned())]);
}

#[test]
fn the_pool_that_the_kernel_makes_to_try_an_import_is_no_imported_pool() {
    let zfs = Zfs::fake(|ioc, cmd, _, dst| {
        assert_eq!(ioc, Ioc::PoolConfigs);
        cmd.zc_cookie = 1;
        let configs = [("tank", 1u64), ("$import-ffff8881-data", 2)].map(|(name, guid)| {
            let config = list_of(&[("pool_guid", guid.into())]);
            (name, config.into())
        });
        put_nvlist(cmd, dst, &list_of(&configs))
    });
    assert_eq!(zfs.pool_names().unwrap(), ["tank"]);
}

#[test]
fn a_pool_is_found_by_its_root_dataset_and_the_list_of_all_pools_is_read_only_when_that_fails() {
    static LISTED: AtomicUsize = AtomicUsize::new(0);
    let zfs = Zfs::fake(|ioc, cmd, _, dst| match (ioc, name(cmd).as_str()) {
        (Ioc::ObjsetStats, "tank") => Ok(()),
        (Ioc::ObjsetStats, "faulted") => Err(Errno::EIO),
        (Ioc::ObjsetStats, "suspended") => Err(Errno::EAGAIN),
        (Ioc::ObjsetStats, "bad%name") => Err(Errno::EINVAL),
        (Ioc::ObjsetStats, name) if name.contains('/') => panic!("{name} was taken for a pool"),
        (Ioc::ObjsetStats, _) => Err(Errno::ENOENT),
        (Ioc::PoolConfigs, _) => {
            LISTED.fetch_add(1, Ordering::Relaxed);
            let mut configs = NvList::new();
            for name in ["tank", "faulted", "suspended"] {
                configs.push(name, NvList::new()).unwrap();
            }
            cmd.zc_cookie = 1;
            put_nvlist(cmd, dst, &configs)
        }
        _ => panic!("unexpected {ioc}"),
    });
    for (name, exists) in [("tank", true), ("tan", false), ("tank/fs", false), ("tank@snap", false)] {
        assert_eq!(zfs.pool_exists(name).unwrap(), exists, "{name}");
    }
    assert_eq!(LISTED.load(Ordering::Relaxed), 0);
    for (name, exists) in [("faulted", true), ("suspended", true), ("bad%name", false)] {
        assert_eq!(zfs.pool_exists(name).unwrap(), exists, "{name}");
    }
    assert_eq!(LISTED.load(Ordering::Relaxed), 3);
    let pool = zfs
        .pool(&PoolArgs {
            name: "tank",
            ..PoolArgs::default()
        })
        .unwrap();
    assert_eq!((pool.name(), pool.mask()), ("tank", PoolMask::empty()));
    let missing = zfs
        .pool(&PoolArgs {
            name: "tan",
            ..PoolArgs::default()
        })
        .unwrap_err();
    assert!(
        matches!(&missing, Error::NoSuchPool(name) if name == "tan"),
        "{missing:?}"
    );
    assert_eq!(missing.errno(), Some(Errno::ENOENT));
}

#[test]
fn a_feature_that_the_loaded_module_lacks_is_not_reported_as_disabled() {
    let mut zfs = Zfs::fake(|ioc, cmd, _, dst| {
        if ioc == Ioc::PoolGetProps {
            return put_nvlist(cmd, dst, &NvList::new());
        }
        let mut stats = vec![0u64; 48];
        stats[1] = 7;
        let root = list_of(&[("type", text("root")), ("vdev_stats", stats.into())]);
        let config = list_of(&[
            ("name", text("tank")),
            ("pool_guid", 1u64.into()),
            ("state", 0u64.into()),
            ("version", 5000u64.into()),
            (
                "feature_stats",
                list_of(&[("com.delphix:hole_birth", 0u64.into())]).into(),
            ),
            ("vdev_tree", root.into()),
        ]);
        put_nvlist(cmd, dst, &config)
    });
    let status = |zfs: &Zfs| {
        let args = PoolArgs {
            name: "tank",
            want: PoolMask::STATUS,
            ..PoolArgs::default()
        };
        zfs.pool(&args).unwrap().status().copied().unwrap()
    };
    assert_eq!(status(&zfs), PoolStatus::FeatDisabled);
    let _module = zfs.support_only("hole_birth");
    assert_eq!(status(&zfs), PoolStatus::Ok);
}

#[test]
fn the_io_statistics_of_every_vdev_come_only_when_asked_for() {
    fn with_queue(kind: &str, pending: u64) -> NvList {
        let queues = list_of(&[("vdev_sync_r_pend_queue", pending.into())]);
        list_of(&[
            ("type", text(kind)),
            ("vdev_stats", vec![0u64; 48].into()),
            ("vdev_stats_ex", queues.into()),
        ])
    }
    let zfs = Zfs::fake(|ioc, cmd, _, dst| {
        assert_eq!(ioc, Ioc::PoolStats);
        let mut root = with_queue("root", 1);
        for (class, pending) in [("children", 2), ("spares", 3), ("l2cache", 4)] {
            root.push(class, vec![with_queue("disk", pending)]).unwrap();
        }
        let config = list_of(&[
            ("name", text("tank")),
            ("pool_guid", 1u64.into()),
            ("state", 0u64.into()),
            ("version", 5000u64.into()),
            ("vdev_tree", root.into()),
        ]);
        put_nvlist(cmd, dst, &config)
    });
    let pending = |want| {
        let pool = zfs
            .pool(&PoolArgs {
                name: "tank",
                want,
                ..PoolArgs::default()
            })
            .unwrap();
        let config = pool.config().unwrap();
        let vdevs = config.vdev_tree.iter().chain(&config.spares).chain(&config.l2cache);
        let pending: Vec<_> = vdevs
            .map(|vdev| vdev.io_stats.as_ref().map(|stats| stats.sync_read.pending))
            .collect();
        (pool.mask(), pending)
    };
    assert_eq!(pending(PoolMask::CONFIG), (PoolMask::CONFIG, vec![None; 4]));
    assert_eq!(
        pending(PoolMask::IO_STATS),
        (
            PoolMask::CONFIG | PoolMask::IO_STATS,
            vec![Some(1), Some(2), Some(3), Some(4)]
        )
    );
}
