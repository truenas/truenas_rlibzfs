// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CString;

use super::*;

fn pool(root: NvList) -> PoolConfig {
    let mut config = NvList::new();
    config.push_string("name", "tank").unwrap();
    config.push("pool_guid", 1u64).unwrap();
    config.push("state", 0u64).unwrap();
    config.push("version", 5000u64).unwrap();
    config.push("vdev_tree", root).unwrap();
    PoolConfig::new(Ioc::PoolStats, &config).unwrap()
}

fn raidz_pool(raidz: impl FnOnce(&mut NvList), leaf: impl FnOnce(&mut NvList)) -> PoolConfig {
    let mut disk = NvList::new();
    disk.push_string("type", "disk").unwrap();
    leaf(&mut disk);
    let mut top = NvList::new();
    top.push_string("type", "raidz").unwrap();
    top.push("nparity", 1u64).unwrap();
    raidz(&mut top);
    top.push("children", vec![disk]).unwrap();
    let mut root = NvList::new();
    root.push_string("type", "root").unwrap();
    root.push("children", vec![top]).unwrap();
    pool(root)
}

fn top(config: &PoolConfig) -> &Vdev {
    &config.vdev_tree.children[0]
}

#[test]
fn a_raidz_vdev_being_expanded_is_read_from_the_boolean_the_kernel_marks_it_with() {
    let expanding = raidz_pool(|top| top.push("raidz_expanding", NvValue::Boolean).unwrap(), |_| {});
    assert!(top(&expanding).raidz_expanding);
    assert!(!top(&raidz_pool(|_| {}, |_| {})).raidz_expanding);
}

#[test]
fn a_leaf_s_device_names_are_read_as_the_bytes_the_kernel_gave_though_they_are_not_utf8() {
    let name = |text: &[u8]| NvValue::String(CString::new(text).unwrap());
    let config = raidz_pool(
        |_| {},
        |leaf| {
            leaf.push("path", name(b"/dev/disk/by-id/ata-\xff\xfe-part1")).unwrap();
            leaf.push("devid", name(b"ata-\xff\xfe-part1")).unwrap();
            leaf.push("phys_path", name(b"pci-0000:00:1f.2-ata-\xff")).unwrap();
            leaf.push("vdev_enc_sysfs_path", name(b"/sys/class/enclosure/\xff"))
                .unwrap();
        },
    );
    let leaf = &top(&config).children[0];
    let path = leaf.path.as_deref().map(|path| path.as_os_str().as_bytes());
    assert_eq!(path, Some(&b"/dev/disk/by-id/ata-\xff\xfe-part1"[..]));
    assert_eq!(
        leaf.devid.as_deref().map(OsStr::as_bytes),
        Some(&b"ata-\xff\xfe-part1"[..])
    );
    assert_eq!(
        leaf.phys_path.as_deref().map(OsStr::as_bytes),
        Some(&b"pci-0000:00:1f.2-ata-\xff"[..])
    );
    let enclosure = leaf.enc_sysfs_path.as_deref().map(|path| path.as_os_str().as_bytes());
    assert_eq!(enclosure, Some(&b"/sys/class/enclosure/\xff"[..]));
}

fn typed(vdev_type: &str, id: u64, pairs: &[(&str, &str)], flags: &[&str]) -> NvList {
    let mut vdev = NvList::new();
    vdev.push_string("type", vdev_type).unwrap();
    vdev.push("id", id).unwrap();
    for (name, value) in pairs {
        vdev.push_string(name, value).unwrap();
    }
    for name in flags {
        vdev.push(name, 1u64).unwrap();
    }
    vdev
}

#[test]
fn top_level_vdevs_are_grouped_as_zpool_status_groups_them_without_holes_or_indirect_vdevs() {
    let mut root = NvList::new();
    root.push_string("type", "root").unwrap();
    root.push(
        "children",
        vec![
            typed("mirror", 0, &[], &[]),
            typed("hole", 1, &[], &["is_hole"]),
            typed("mirror", 2, &[("alloc_bias", "log")], &["is_log"]),
            typed("indirect", 3, &[], &[]),
            typed("mirror", 4, &[("alloc_bias", "special")], &[]),
            typed("disk", 5, &[("alloc_bias", "dedup")], &[]),
            typed("raidz", 6, &[], &[]),
            typed("mirror", 7, &[("alloc_bias", "elsewhere")], &[]),
        ],
    )
    .unwrap();
    root.push("spares", vec![typed("disk", 8, &[], &[])]).unwrap();
    root.push("l2cache", vec![typed("disk", 9, &[], &[])]).unwrap();
    let config = pool(root);
    let ids = |class| config.vdevs(class).map(|vdev| vdev.id).collect::<Vec<_>>();
    assert_eq!(ids(VdevClass::Storage), [0, 6]);
    assert_eq!(ids(VdevClass::Log), [2]);
    assert_eq!(ids(VdevClass::Special), [4]);
    assert_eq!(ids(VdevClass::Dedup), [5]);
    assert_eq!(ids(VdevClass::Spare), [8]);
    assert_eq!(ids(VdevClass::Cache), [9]);
}

#[test]
fn a_scan_is_done_by_what_it_issued_of_what_it_did_not_skip_and_only_while_it_runs() {
    let scan = |state, to_examine, skipped, issued| ScanStats {
        state,
        to_examine,
        skipped,
        issued,
        ..ScanStats::new(Ioc::PoolStats, &NvValue::Uint64Array(vec![0; 22])).unwrap()
    };
    assert_eq!(scan(ScanState::Scanning, 1000, 200, 200).percent_done(), Some(25.0));
    assert_eq!(scan(ScanState::Finished, 1000, 200, 800).percent_done(), None);
    assert_eq!(scan(ScanState::Scanning, 200, 200, 0).percent_done(), None);
    assert_eq!(scan(ScanState::Scanning, 100, 200, 0).percent_done(), None);
}

#[test]
fn vdev_states_and_scans_are_named_by_their_constants_with_a_healthy_vdev_online() {
    let Some(header) = truenas_zfs_ioctl::testing::zfs_source("include/sys/fs/zfs.h") else {
        return;
    };
    let constants = |close: &str, prefix: &str| -> Vec<String> {
        truenas_zfs_ioctl::testing::enum_body(&header, "{", close)
            .lines()
            .filter_map(|line| line.trim().strip_prefix(prefix))
            .map(|line| line.split([',', ' ', '\t']).next().unwrap().to_owned())
            .filter(|name| !name.ends_with("FUNCS") && !name.starts_with("NUM_"))
            .collect()
    };
    let states: Vec<_> = (0..).map(VdevState::from_code).map_while(VdevState::name).collect();
    let mut theirs = constants("} vdev_state_t;", "VDEV_STATE_");
    *theirs.last_mut().unwrap() = "ONLINE".to_owned();
    assert_eq!(states, theirs);
    let funcs: Vec<_> = (0..).map(ScanFunc::from_code).map_while(ScanFunc::name).collect();
    assert_eq!(funcs, constants("} pool_scan_func_t;", "POOL_SCAN_"));
    let states: Vec<_> = (0..).map(ScanState::from_code).map_while(ScanState::name).collect();
    assert_eq!(states, constants("} dsl_scan_state_t;", "DSS_"));
}

#[test]
fn a_distributed_spare_names_the_draid_vdev_it_belongs_to() {
    let mut spare = typed("dspare", 0, &[("path", "draid1-0-0")], &["is_spare"]);
    spare.push("top_guid", 77u64).unwrap();
    let mut root = NvList::new();
    root.push_string("type", "root").unwrap();
    root.push("children", vec![typed("draid", 0, &[], &[])]).unwrap();
    root.push("spares", vec![spare]).unwrap();
    let config = pool(root);
    let tops: Vec<Option<u64>> = config.vdevs(VdevClass::Spare).map(|vdev| vdev.top_guid).collect();
    assert_eq!(tops, [Some(77)]);
}

#[test]
fn a_state_gives_back_the_kernel_s_number_even_when_the_crate_does_not_know_it() {
    let numbers: [fn(u64) -> u64; 8] = [
        |code| VdevState::from_code(code).code(),
        |code| VdevAux::from_code(code).code(),
        |code| PoolState::from_code(code).code(),
        |code| ScanFunc::from_code(code).code(),
        |code| ScanState::from_code(code).code(),
        |code| ActionState::from_code(code).code(),
        |code| RebuildState::from_code(code).code(),
        |code| CheckpointState::from_code(code).code(),
    ];
    for number in numbers {
        for code in 0..64 {
            assert_eq!(number(code), code);
        }
    }
}
