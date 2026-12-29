// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::Ioc;

use super::*;
use crate::pool::topology::tests::vdev;

fn leaf(kind: &str, id: u64, guid: u64, path: &str, more: &[(&str, u64)]) -> NvList {
    let mut leaf = vdev(kind, id, guid, more, Vec::new());
    leaf.push_string("path", path).unwrap();
    leaf
}

fn pool() -> PoolConfig {
    let whole = [("whole_disk", 1)];
    let mirror = vdev(
        "mirror",
        0,
        1,
        &[],
        vec![
            leaf("disk", 0, 11, "/dev/sda1", &whole),
            leaf("file", 1, 12, "/var/tmp/f1", &[]),
        ],
    );
    let spare = vdev(
        "spare",
        3,
        4,
        &[],
        vec![
            leaf("disk", 0, 41, "/dev/sde", &[]),
            leaf("disk", 1, 42, "/dev/sdf", &[("is_spare", 1)]),
        ],
    );
    let raidz = vdev(
        "raidz",
        1,
        2,
        &[("nparity", 2)],
        vec![
            leaf("disk", 0, 21, "/dev/disk/by-partuuid/aaaa", &[]),
            leaf("disk", 1, 22, "/dev/disk/by-id/ata-X-part1", &whole),
            leaf("disk", 2, 23, "/dev//sdc", &[]),
            spare,
        ],
    );
    let log = leaf("disk", 2, 31, "/dev/sdd", &[("is_log", 1)]);
    let draid = vdev(
        "draid",
        3,
        5,
        &[("nparity", 1)],
        vec![leaf("file", 0, 51, "/f/d0", &[]), leaf("file", 1, 52, "/f/d1", &[])],
    );
    let mut root = vdev("root", 0, 100, &[], vec![mirror, raidz, log, draid]);
    root.push(
        "spares",
        vec![
            leaf("disk", 0, 42, "/dev/sdf", &[]),
            leaf("disk", 0, 61, "/dev/sdg", &[]),
            leaf("dspare", 0, 62, "draid1-3-0", &[]),
        ],
    )
    .unwrap();
    root.push("l2cache", vec![leaf("disk", 0, 71, "/dev/nvme0n1p1", &whole)])
        .unwrap();
    let mut config = NvList::new();
    config.push_string("name", "tank").unwrap();
    config.push("pool_guid", 100u64).unwrap();
    config.push("state", 0u64).unwrap();
    config.push("version", 5000u64).unwrap();
    config.push("vdev_tree", root).unwrap();
    PoolConfig::new(Ioc::PoolStats, &config).unwrap()
}

fn found(config: &PoolConfig, name: &str) -> Option<(u64, u64, bool, bool, bool)> {
    find_vdev(config, name).map(|found| (found.vdev.guid, found.top.guid, found.spare, found.cache, found.log))
}

#[test]
fn a_guid_finds_its_vdev_in_any_base_strtoull_reads_and_only_when_the_whole_name_is_the_number() {
    let config = pool();
    let guid = |name| found(&config, name).map(|found| found.0);
    for name in ["11", "0xb", "0XB", "013", " 11", "+11"] {
        assert_eq!(guid(name), Some(11), "{name}");
    }
    assert_eq!(guid("100"), Some(100));
    assert_eq!(found(&config, "42"), Some((42, 2, false, false, false)));
    assert_eq!(found(&config, "61"), Some((61, 61, true, false, false)));
    assert_eq!(found(&config, "71"), Some((71, 71, false, true, false)));
    for name in ["11x", "0", "", "0x", "-11", "99999999999999999999"] {
        assert_eq!(guid(name), None, "{name}");
    }
}

#[test]
fn an_interior_name_finds_the_vdev_of_its_type_id_and_parity_as_libzfs_reads_it() {
    let config = pool();
    let guid = |name| found(&config, name).map(|found| found.0);
    let cases = [
        ("mirror-0", Some(1)),
        ("mirror-1", None),
        ("raidz-1", Some(2)),
        ("raidz2-1", Some(2)),
        ("raidz1-1", None),
        ("raidz4-1", None),
        ("raidz22-1", None),
        ("draid-3", Some(5)),
        ("draid1-3", Some(5)),
        ("draid1:2d:1s:4c-3", Some(5)),
        ("draid2:2d-3", None),
        ("spare-3", Some(4)),
        ("replacing-0", None),
        ("root-0", Some(100)),
        ("mirror-0abc", Some(1)),
        ("mirror-", Some(1)),
        ("mirror", None),
        ("mirror-99999999999999999999", None),
    ];
    for (name, expected) in cases {
        assert_eq!(guid(name), expected, "{name}");
    }
    assert_eq!(found(&config, "mirror-0"), Some((1, 1, false, false, false)));
    assert_eq!(found(&config, "spare-3"), Some((4, 2, false, false, false)));
    assert_eq!(found(&config, "root-0"), Some((100, 100, false, false, false)));
}

#[test]
fn a_path_finds_its_leaf_absolute_or_short_with_a_whole_disk_s_partition_left_off() {
    let config = pool();
    let cases = [
        ("/dev/sda", Some((11, 1, false, false, false))),
        ("sda", Some((11, 1, false, false, false))),
        ("/dev/sda1", Some((11, 1, false, false, false))),
        ("sda1", None),
        ("/var/tmp/f1", Some((12, 1, false, false, false))),
        ("f1", None),
        ("aaaa", Some((21, 2, false, false, false))),
        ("/dev/disk/by-partuuid/aaaa", Some((21, 2, false, false, false))),
        ("ata-X", Some((22, 2, false, false, false))),
        ("/dev/disk/by-id/ata-X", Some((22, 2, false, false, false))),
        ("/dev/sdc", Some((23, 2, false, false, false))),
        ("sdc", Some((23, 2, false, false, false))),
        ("/dev//sdc", Some((23, 2, false, false, false))),
        ("sdd", Some((31, 31, false, false, true))),
        ("sde", Some((41, 2, false, false, false))),
        ("sdf", Some((42, 2, false, false, false))),
        ("sdg", Some((61, 61, true, false, false))),
        ("draid1-3-0", Some((62, 62, true, false, false))),
        ("nvme0n1", Some((71, 71, false, true, false))),
        ("/dev/nvme0n1p1", Some((71, 71, false, true, false))),
        ("/f/d1", Some((52, 5, false, false, false))),
        ("sdz", None),
    ];
    for (name, expected) in cases {
        assert_eq!(found(&config, name), expected, "{name}");
    }
}

#[test]
fn a_draid_spare_is_draid_and_three_numbers_as_sscanf_reads_them() {
    for name in ["draid1-0-0", "draid2-10-3", "draid1-0-0x", "draid 1- 2-+3"] {
        assert!(is_draid_spare(name), "{name}");
    }
    for name in ["draid1-0", "draid1:2d-0-0", "draid-0-0", "raidz1-0-0", "draid1-0-"] {
        assert!(!is_draid_spare(name), "{name}");
    }
}
