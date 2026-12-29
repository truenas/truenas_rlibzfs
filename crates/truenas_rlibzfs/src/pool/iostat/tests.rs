// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::testing::{enum_body, zfs_define, zfs_source};

use super::*;

#[test]
fn each_queue_and_histogram_is_the_one_that_the_kernel_puts_under_its_name() {
    let Some(source) = zfs_source("module/zfs/vdev_label.c") else {
        return;
    };
    let added = enum_body(&source, "/* ZIOs in flight to disk */", "/* IO delays */");
    let mut list = NvList::new();
    let mut theirs = BTreeMap::new();
    for (number, call) in (1..).zip(added.split("fnvlist_add_uint64").skip(1)) {
        let mut args = call.split(',').map(str::trim);
        let name = zfs_define(args.nth(1).unwrap()).unwrap();
        let (field, _) = args.next().unwrap().split_once(']').unwrap();
        let value = match call.starts_with("_array") {
            true => NvValue::Uint64Array(vec![number]),
            false => NvValue::Uint64(number),
        };
        list.push(&name, value).unwrap();
        theirs.insert(format!("{field}]"), vec![number]);
    }
    let stats = VdevIoStats::new(Ioc::PoolStats, &NvValue::Nvlist(list)).unwrap();
    let mut ours = BTreeMap::new();
    for (class, stats) in [
        ("SYNC_READ", stats.sync_read),
        ("SYNC_WRITE", stats.sync_write),
        ("ASYNC_READ", stats.async_read),
        ("ASYNC_WRITE", stats.async_write),
        ("SCRUB", stats.scrub),
        ("TRIM", stats.trim),
        ("REBUILD", stats.rebuild),
    ] {
        for (field, counts) in [
            ("active_queue", vec![stats.active]),
            ("pend_queue", vec![stats.pending]),
            ("queue_histo", stats.queue_wait),
            ("ind_histo", stats.individual_sizes),
            ("agg_histo", stats.aggregated_sizes),
        ] {
            ours.insert(format!("vsx->vsx_{field}[ZIO_PRIORITY_{class}]"), counts);
        }
    }
    for (field, counts) in [
        ("total_histo[ZIO_TYPE_READ]", stats.read_total_wait),
        ("total_histo[ZIO_TYPE_WRITE]", stats.write_total_wait),
        ("disk_histo[ZIO_TYPE_READ]", stats.read_disk_wait),
        ("disk_histo[ZIO_TYPE_WRITE]", stats.write_disk_wait),
    ] {
        ours.insert(format!("vsx->vsx_{field}"), counts);
    }
    assert_eq!(ours, theirs);
}
