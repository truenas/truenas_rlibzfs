// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_rlibzfs::truenas_nvpair::{NvList, NvValue};
use truenas_rlibzfs::truenas_zfs_ioctl::Ioc;
use truenas_rlibzfs::{Errno, PoolState};
use truenas_zfs_ioctl::testing::{list_of, name as name_in, put_nvlist, text as string};

use super::*;
use crate::block::rlibzfs_free;
use crate::testing::{kernel, last, numbers, slice, text, zeroed};
use crate::vdev::rlibzfs_vdev_class::{self, *};

fn vdev(kind: &str, id: u64, more: &[(&str, NvValue)]) -> NvList {
    let mut vdev = list_of(&[("type", string(kind)), ("id", id.into()), ("guid", (100 + id).into())]);
    for (name, value) in more {
        vdev.push(name, value.clone()).unwrap();
    }
    vdev
}

fn disk(id: u64, path: &str) -> NvList {
    vdev("disk", id, &[("path", string(path))])
}

fn stats(state: u64, aux: u64) -> NvValue {
    let mut words = vec![0; 48];
    words[1..3].copy_from_slice(&[state, aux]);
    words.into()
}

fn config(root: NvList) -> NvList {
    list_of(&[
        ("name", string("tank")),
        ("pool_guid", 1u64.into()),
        ("state", 0u64.into()),
        ("version", 5000u64.into()),
        ("error_count", 3u64.into()),
        (
            "feature_stats",
            list_of(&[
                ("com.delphix:async_destroy", 0u64.into()),
                ("org.example:new", 2u64.into()),
            ])
            .into(),
        ),
        ("vdev_tree", root.into()),
    ])
}

fn serving(config: NvList, errno: Errno) -> rlibzfs {
    kernel(move |ioc, cmd, _, dst| match (ioc, name_in(cmd).as_str()) {
        (Ioc::PoolStats, "tank") => {
            cmd.zc_cookie = errno.0 as u64;
            put_nvlist(cmd, dst, &config)
        }
        (Ioc::PoolGetProps, "tank") => Err(Errno::EIO),
        _ => Err(Errno::ENOENT),
    })
}

fn read(zfs: &rlibzfs, args: rlibzfs_pool_args, check: impl FnOnce(&rlibzfs_pool)) {
    let pool = unsafe { rlibzfs_pool(zfs, &raw const args) };
    check(unsafe { pool.as_ref() }.unwrap_or_else(|| panic!("{:?}", text(last().text))));
    unsafe { rlibzfs_free(pool.cast()) };
}

fn named(vdevs: *const rlibzfs_vdev, count: usize) -> Vec<(&'static str, rlibzfs_vdev_class)> {
    let vdevs = slice(vdevs, count).iter();
    vdevs.map(|vdev| (text(vdev.name).unwrap(), vdev.vdev_class)).collect()
}

#[test]
fn each_vdev_has_its_name_and_its_class() {
    let disks = vec![disk(0, "/dev/sda1"), disk(1, "/dev/sdb1")];
    let raidz = vdev("raidz", 0, &[("nparity", 1u64.into()), ("children", disks.into())]);
    let tops = vec![
        raidz,
        vdev("hole", 1, &[("is_hole", 1u64.into())]),
        vdev("disk", 2, &[("path", string("/dev/sdc1")), ("is_log", 1u64.into())]),
        vdev(
            "disk",
            3,
            &[("path", string("/dev/sdd1")), ("alloc_bias", string("special"))],
        ),
        vdev(
            "disk",
            4,
            &[("path", string("/dev/sde1")), ("alloc_bias", string("dedup"))],
        ),
    ];
    let root = vdev(
        "root",
        0,
        &[
            ("vdev_stats", stats(7, 0)),
            ("children", tops.into()),
            ("spares", vec![disk(0, "/dev/sdf1")].into()),
            ("l2cache", vec![disk(0, "/dev/sdg1")].into()),
        ],
    );
    let zfs = serving(config(root), Errno(0));
    let args = rlibzfs_pool_args {
        name: c"tank".as_ptr(),
        want: RLIBZFS_POOL_CONFIG,
        ..zeroed()
    };
    read(&zfs, args, |pool| {
        assert_eq!(
            (text(pool.name), pool.mask, pool.errnum),
            (Some("tank"), RLIBZFS_POOL_CONFIG, 0)
        );
        assert!(pool.props.is_null() && pool.status.is_null());
        let config = unsafe { &*pool.config };
        let tree = &config.vdev_tree;
        let expected = [
            ("raidz1-0", RLIBZFS_VDEV_CLASS_STORAGE),
            ("hole-1", RLIBZFS_VDEV_CLASS_NONE),
            ("sdc1", RLIBZFS_VDEV_CLASS_LOG),
            ("sdd1", RLIBZFS_VDEV_CLASS_SPECIAL),
            ("sde1", RLIBZFS_VDEV_CLASS_DEDUP),
        ];
        assert_eq!(named(tree.children, tree.num_children), expected);
        let raidz = unsafe { &*tree.children };
        assert_eq!(
            (text(raidz.vdev_type), text(raidz.type_name)),
            (Some("raidz"), Some("raidz1"))
        );
        let disks = [("sda1", RLIBZFS_VDEV_CLASS_NONE), ("sdb1", RLIBZFS_VDEV_CLASS_NONE)];
        assert_eq!(named(raidz.children, raidz.num_children), disks);
        assert_eq!(
            named(config.spares, config.num_spares),
            [("sdf1", RLIBZFS_VDEV_CLASS_SPARE)]
        );
        assert_eq!(
            named(config.l2cache, config.num_l2cache),
            [("sdg1", RLIBZFS_VDEV_CLASS_CACHE)]
        );
        let used = slice(config.feature_stats, config.num_feature_stats).iter();
        let used: Vec<_> = used.map(|stat| (text(stat.guid).unwrap(), stat.refcount)).collect();
        assert_eq!(used, [("com.delphix:async_destroy", 0), ("org.example:new", 2)]);
        let state_of = |name: &str| {
            let mut features = slice(pool.features, pool.num_features).iter();
            features.find(|feature| text(feature.name) == Some(name)).unwrap().state
        };
        assert_eq!(
            state_of("async_destroy"),
            rlibzfs_feature_state::RLIBZFS_FEATURE_STATE_ENABLED
        );
        assert_eq!(
            state_of("org.example:new"),
            rlibzfs_feature_state::RLIBZFS_FEATURE_STATE_ACTIVE
        );
        assert_eq!(
            state_of("bookmarks"),
            rlibzfs_feature_state::RLIBZFS_FEATURE_STATE_DISABLED
        );
    });
    let mut args = args;
    args.vdev_names.full_path = MaybeUninit::new(true);
    read(&zfs, args, |pool| {
        let raidz = unsafe { &*(*pool.config).vdev_tree.children };
        assert_eq!(text(unsafe { (*raidz.children).name }), Some("/dev/sda1"));
    });
}

#[test]
fn a_pool_that_cannot_be_opened_still_has_its_configuration_and_the_reason() {
    let root = vdev("root", 0, &[("vdev_stats", stats(4, 2))]);
    let zfs = serving(config(root), Errno::EIO);
    let args = rlibzfs_pool_args {
        name: c"tank".as_ptr(),
        want: RLIBZFS_POOL_CONFIG,
        all_props: MaybeUninit::new(true),
        ..zeroed()
    };
    read(&zfs, args, |pool| {
        assert_eq!(pool.errnum, Errno::EIO.0);
        assert_eq!(pool.health, rlibzfs_health::RLIBZFS_HEALTH_FAULTED);
        assert!(pool.props.is_null());
        let tree = unsafe { &(*pool.config).vdev_tree };
        assert_eq!(unsafe { (*tree.stats).health }, rlibzfs_health::RLIBZFS_HEALTH_FAULTED);
    });
}

#[test]
fn a_status_has_what_is_said_about_it() {
    let arena = &mut Arena::default();
    let explanation = StatusExplanation {
        reason: "why".into(),
        action: Some("do".into()),
        url: Some("see".into()),
    };
    let info = (PoolStatus::CorruptData, Some(explanation)).give(arena);
    assert_eq!(text(info.msgid), Some("ZFS-8000-8A"));
    let said = [info.reason, info.action, info.url].map(text);
    assert_eq!(said, [Some("why"), Some("do"), Some("see")]);
    let ok = (PoolStatus::Ok, None).give(arena);
    assert_eq!([ok.msgid, ok.reason, ok.action, ok.url].map(text), [None; 4]);
    let kinds = |status: PoolStatus| {
        let info = (status, None).give(&mut Arena::default());
        [
            info.is_recoverable_error,
            info.is_unrecoverable_error,
            info.is_suspended,
        ]
    };
    assert_eq!(kinds(PoolStatus::MissingDevR), [true, false, false]);
    assert_eq!(kinds(PoolStatus::CorruptPool), [false, true, false]);
    assert!(kinds(PoolStatus::IoFailureWait)[2]);
}

#[test]
fn each_state_of_a_pool_has_the_number_of_the_kernel_or_libzfs() {
    numbers(PoolState::code);
    numbers(ScanFunc::code);
    numbers(ScanState::code);
    numbers(CheckpointState::code);
    numbers(|status: PoolStatus| status.code().into());
}
