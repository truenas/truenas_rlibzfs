// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;

fn files(paths: &[&'static str]) -> Vec<Device<'static>> {
    paths.iter().map(|&path| Device::File(path)).collect()
}

fn leaf(kind: &str, path: &str, ashift: u64) -> NvList {
    let mut vdev = NvList::new();
    vdev.push_string("type", kind).unwrap();
    vdev.push_string("path", path).unwrap();
    if kind == "disk" {
        vdev.push("whole_disk", 0u64).unwrap();
    }
    if ashift != 0 {
        vdev.push("ashift", ashift).unwrap();
    }
    vdev
}

fn leaves(paths: &[&str], ashift: u64) -> NvValue {
    NvValue::NvlistArray(paths.iter().map(|path| leaf("file", path, ashift)).collect())
}

fn refusal(vdevs: &PoolVdevs<'_>, force: bool) -> Option<PoolRefusal> {
    match check_new_vdevs("tank", vdevs, force) {
        Ok(()) => None,
        Err(Error::PoolRefused { pool, reason }) if pool == "tank" => Some(reason),
        Err(e) => panic!("{e:?}"),
    }
}

fn vdev_refusal(class: VdevClass, index: usize, reason: VdevRefusal) -> Option<PoolRefusal> {
    Some(PoolRefusal::Vdev { class, index, reason })
}

fn storage(storage: Vec<VdevSpec<'static>>) -> PoolVdevs<'static> {
    PoolVdevs {
        storage,
        ..PoolVdevs::default()
    }
}

#[test]
fn a_block_device_is_a_whole_disk_by_libefi_s_rules_for_its_kernel_name() {
    let whole = [
        "sda", "sdaa", "sda0", "hdb", "vda", "xvda", "md0", "md127", "md0p", "md0p0", "zd0", "zd16", "nvme0n1",
        "nvme12n3", "nvme0n1p",
    ];
    let not_whole = [
        "sda1",
        "sdab12",
        "hdb3",
        "vda2",
        "xvda1",
        "md",
        "mdp1",
        "md127p1",
        "zd",
        "zd16p2",
        "nvme0n1p1",
        "nvme0c0n1",
        "nvmen1",
        "nvme0n",
        "nvme",
        "dm-0",
        "loop0",
        "ram0",
        "sr0",
        "mmcblk0",
        "nbd0",
        "",
    ];
    for name in whole {
        assert!(whole_disk_name(name), "{name}");
    }
    for name in not_whole {
        assert!(!whole_disk_name(name), "{name}");
    }
}

#[test]
fn a_draid_takes_the_data_devices_zpool_create_picks_and_the_groups_that_fill_a_slice() {
    let layout = |parity, data, spares, devices| {
        draid_layout(parity, data, spares, devices).map(|layout| (layout.data, layout.spares, layout.groups))
    };
    assert_eq!(layout(1, None, 1, 5), Ok((3, 1, 1)));
    assert_eq!(layout(1, Some(2), 1, 5), Ok((2, 1, 4)));
    assert_eq!(layout(1, None, 0, 11), Ok((8, 0, 11)));
    assert_eq!(layout(1, None, 0, 255), Ok((8, 0, 85)));
    assert_eq!(layout(2, None, 2, 14), Ok((8, 2, 6)));
    assert_eq!(layout(1, None, 101, 255), Err(VdevRefusal::TooManySpares));
    assert_eq!(layout(1, None, 100, 101), Err(VdevRefusal::NoDataDevices));
    assert_eq!(layout(1, Some(0), 0, 4), Err(VdevRefusal::NoDataDevices));
    assert_eq!(layout(1, None, 0, 256), Err(VdevRefusal::TooManyDevices { most: 255 }));
    assert_eq!(layout(1, Some(5), 1, 6), Err(VdevRefusal::TooFewDevices { least: 7 }));
    assert_eq!(
        layout(1, Some(u64::MAX), 1, 6),
        Err(VdevRefusal::TooFewDevices { least: u64::MAX })
    );
}

#[test]
fn the_vdev_tree_holds_each_class_as_truenas_pylibzfs_builds_it_with_ashift_on_each_leaf_as_zpool_create_puts_it() {
    let vdevs = PoolVdevs {
        storage: vec![
            VdevSpec::Mirror(files(&["/m0", "/m1"])),
            VdevSpec::RaidZ {
                parity: Parity::Double,
                devices: files(&["/r0", "/r1", "/r2"]),
            },
            VdevSpec::DRaid {
                parity: Parity::Single,
                data: Some(2),
                spares: 1,
                devices: files(&["/d0", "/d1", "/d2", "/d3", "/d4"]),
            },
        ],
        log: vec![VdevSpec::Device(Device::Disk("/nonexistent/log"))],
        special: vec![VdevSpec::Mirror(files(&["/s0", "/s1"]))],
        dedup: vec![VdevSpec::Device(Device::File("/dd"))],
        cache: vec![Device::File("/c0")],
        spares: vec![Device::Disk("/nonexistent/spare")],
    };
    for ashift in [0, 12] {
        let top = |kind: &str, extra: &[(&str, u64)], children: &[&str]| {
            let mut vdev = NvList::new();
            vdev.push_string("type", kind).unwrap();
            for (name, value) in extra {
                vdev.push(name, *value).unwrap();
            }
            vdev.push("children", leaves(children, ashift)).unwrap();
            vdev
        };
        let mut log = leaf("disk", "/nonexistent/log", ashift);
        log.push("is_log", 1u64).unwrap();
        log.push_string("alloc_bias", "log").unwrap();
        let mut special = top("mirror", &[], &["/s0", "/s1"]);
        special.push_string("alloc_bias", "special").unwrap();
        let mut dedup = leaf("file", "/dd", ashift);
        dedup.push_string("alloc_bias", "dedup").unwrap();
        let mut expected = NvList::new();
        expected.push_string("type", "root").unwrap();
        let children = vec![
            top("mirror", &[], &["/m0", "/m1"]),
            top("raidz", &[("nparity", 2)], &["/r0", "/r1", "/r2"]),
            top(
                "draid",
                &[
                    ("nparity", 1),
                    ("draid_ndata", 2),
                    ("draid_nspares", 1),
                    ("draid_ngroups", 4),
                ],
                &["/d0", "/d1", "/d2", "/d3", "/d4"],
            ),
            log,
            special,
            dedup,
        ];
        expected.push("children", NvValue::NvlistArray(children)).unwrap();
        expected
            .push(
                "spares",
                NvValue::NvlistArray(vec![leaf("disk", "/nonexistent/spare", ashift)]),
            )
            .unwrap();
        expected.push("l2cache", leaves(&["/c0"], ashift)).unwrap();
        assert_eq!(new_vdev_tree(&vdevs, ashift), expected, "ashift {ashift}");
    }
}

#[test]
fn a_pool_of_storage_vdevs_alone_has_no_spares_or_l2cache_in_its_tree() {
    let tree = new_vdev_tree(&storage(vec![VdevSpec::Device(Device::File("/f"))]), 0);
    let names: Vec<&str> = tree.iter().filter_map(|pair| pair.name_str()).collect();
    assert_eq!(names, ["type", "children"]);
}

#[test]
fn vdevs_truenas_pylibzfs_refuses_are_refused_and_force_skips_only_its_policy() {
    let raidz = |parity, paths: &[&'static str]| VdevSpec::RaidZ {
        parity,
        devices: files(paths),
    };
    let draid = |spares| VdevSpec::DRaid {
        parity: Parity::Single,
        data: None,
        spares,
        devices: files(&["/a", "/b", "/c", "/d"]),
    };
    let mirror = |paths: &[&'static str]| VdevSpec::Mirror(files(paths));
    let wide: Vec<&'static str> = ["/0", "/1", "/2", "/3", "/4", "/5", "/6", "/7", "/8"]
        .into_iter()
        .chain(["/9", "/10", "/11", "/12", "/13", "/14", "/15"])
        .collect();
    let policy: Vec<(PoolVdevs<'static>, Option<PoolRefusal>)> = vec![
        (
            storage(vec![mirror(&["/a"])]),
            vdev_refusal(VdevClass::Storage, 0, VdevRefusal::TooFewDevices { least: 2 }),
        ),
        (
            storage(vec![raidz(Parity::Single, &["/a"])]),
            vdev_refusal(VdevClass::Storage, 0, VdevRefusal::TooFewDevices { least: 2 }),
        ),
        (
            storage(vec![raidz(Parity::Double, &["/a", "/b"])]),
            vdev_refusal(VdevClass::Storage, 0, VdevRefusal::TooFewDevices { least: 3 }),
        ),
        (
            storage(vec![raidz(Parity::Triple, &["/a", "/b", "/c"])]),
            vdev_refusal(VdevClass::Storage, 0, VdevRefusal::TooFewDevices { least: 4 }),
        ),
        (
            storage(vec![mirror(&["/a", "/b"]), raidz(Parity::Single, &["/c", "/d"])]),
            vdev_refusal(VdevClass::Storage, 1, VdevRefusal::NotLikeFirst),
        ),
        (
            storage(vec![
                VdevSpec::Device(Device::Disk("/a")),
                VdevSpec::Device(Device::File("/b")),
            ]),
            vdev_refusal(VdevClass::Storage, 1, VdevRefusal::NotLikeFirst),
        ),
        (
            storage(vec![
                raidz(Parity::Single, &["/a", "/b", "/c"]),
                raidz(Parity::Double, &["/d", "/e", "/f"]),
            ]),
            vdev_refusal(VdevClass::Storage, 1, VdevRefusal::NotLikeFirst),
        ),
        (
            storage(vec![mirror(&["/a", "/b"]), mirror(&["/c", "/d", "/e"])]),
            vdev_refusal(VdevClass::Storage, 1, VdevRefusal::NotAsWideAsFirst),
        ),
        (
            storage(vec![mirror(&["/a", "/b", "/c", "/d", "/e"])]),
            vdev_refusal(VdevClass::Storage, 0, VdevRefusal::TooManyDevices { most: 4 }),
        ),
        (
            storage(vec![raidz(Parity::Single, &wide)]),
            vdev_refusal(VdevClass::Storage, 0, VdevRefusal::TooManyDevices { most: 15 }),
        ),
        (
            PoolVdevs {
                special: vec![VdevSpec::Device(Device::File("/s"))],
                ..storage(vec![mirror(&["/a", "/b"])])
            },
            vdev_refusal(VdevClass::Special, 0, VdevRefusal::NoRedundancy),
        ),
        (
            PoolVdevs {
                dedup: vec![mirror(&["/d", "/e"]), VdevSpec::Device(Device::File("/f"))],
                ..storage(vec![raidz(Parity::Single, &["/a", "/b", "/c"])])
            },
            vdev_refusal(VdevClass::Dedup, 1, VdevRefusal::NoRedundancy),
        ),
    ];
    for (vdevs, expected) in &policy {
        assert_eq!(refusal(vdevs, false), *expected, "{vdevs:?}");
        assert_eq!(refusal(vdevs, true), None, "{vdevs:?}");
    }
    let allowed = [
        storage(vec![mirror(&["/a", "/b", "/c", "/d"])]),
        storage(vec![raidz(Parity::Single, &wide[..15])]),
        storage(vec![
            VdevSpec::Device(Device::File("/a")),
            VdevSpec::Device(Device::File("/b")),
        ]),
        PoolVdevs {
            special: vec![VdevSpec::Device(Device::File("/s"))],
            log: vec![mirror(&["/l"])],
            ..storage(vec![VdevSpec::Device(Device::File("/a"))])
        },
        storage(vec![draid(0), draid(1)]),
    ];
    for vdevs in &allowed {
        assert_eq!(refusal(vdevs, false), None, "{vdevs:?}");
    }
    let structure: Vec<(PoolVdevs<'static>, Option<PoolRefusal>)> = vec![
        (PoolVdevs::default(), Some(PoolRefusal::NoStorage)),
        (
            PoolVdevs {
                log: vec![mirror(&["/l0", "/l1"]), raidz(Parity::Single, &["/l2", "/l3"])],
                ..storage(vec![VdevSpec::Device(Device::File("/a"))])
            },
            vdev_refusal(VdevClass::Log, 1, VdevRefusal::NotDeviceOrMirror),
        ),
        (
            PoolVdevs {
                special: vec![draid(0)],
                ..storage(vec![VdevSpec::Device(Device::File("/a"))])
            },
            vdev_refusal(VdevClass::Special, 0, VdevRefusal::DRaid),
        ),
        (
            PoolVdevs {
                dedup: vec![draid(0)],
                ..storage(vec![VdevSpec::Device(Device::File("/a"))])
            },
            vdev_refusal(VdevClass::Dedup, 0, VdevRefusal::DRaid),
        ),
        (
            storage(vec![draid(0), draid(101)]),
            vdev_refusal(VdevClass::Storage, 1, VdevRefusal::TooManySpares),
        ),
        (
            PoolVdevs {
                log: vec![mirror(&["/l0", "/l\0"])],
                ..storage(vec![VdevSpec::Device(Device::File("/a"))])
            },
            vdev_refusal(VdevClass::Log, 0, VdevRefusal::NulInPath),
        ),
        (
            PoolVdevs {
                cache: vec![Device::File("/c0"), Device::File("/c\0")],
                ..storage(vec![VdevSpec::Device(Device::File("/a"))])
            },
            vdev_refusal(VdevClass::Cache, 1, VdevRefusal::NulInPath),
        ),
        (
            PoolVdevs {
                spares: vec![Device::Disk("/s\0")],
                ..storage(vec![VdevSpec::Device(Device::File("/a"))])
            },
            vdev_refusal(VdevClass::Spare, 0, VdevRefusal::NulInPath),
        ),
    ];
    for (vdevs, expected) in &structure {
        assert_eq!(refusal(vdevs, true), *expected, "{vdevs:?}");
        assert_eq!(refusal(vdevs, false), *expected, "{vdevs:?}");
    }
}
