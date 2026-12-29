// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::super::tests::{pylibzfs, table};
use super::super::{PropDesc, Property, pool, resource};
use super::*;

const PYLIBZFS: &str = "
import truenas_pylibzfs
sets = truenas_pylibzfs.property_sets
for name in sorted(dir(sets)):
    if name.endswith(('PROPERTIES', 'SPACE')):
        print(name, *sorted(prop.value for prop in getattr(sets, name)))
";

fn kernel_indices<P: Property>(members: impl Iterator<Item = P>, hidden: &'static [(usize, PropDesc)]) -> Vec<usize> {
    let table = table::<P>(hidden);
    let mut out: Vec<usize> = members
        .map(|prop| table.iter().position(|&desc| std::ptr::eq(desc, prop.desc())).unwrap())
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn the_named_sets_match_truenas_pylibzfs() {
    let Some(out) = pylibzfs(PYLIBZFS) else { return };
    let resources = [
        ("ZFS_FILESYSTEM_PROPERTIES", ZfsPropSet::FILESYSTEM),
        ("ZFS_FILESYSTEM_READONLY_PROPERTIES", ZfsPropSet::FILESYSTEM_READONLY),
        ("ZFS_FILESYSTEM_SNAPSHOT_PROPERTIES", ZfsPropSet::FILESYSTEM_SNAPSHOT),
        (
            "ZFS_FILESYSTEM_SNAPSHOT_READONLY_PROPERTIES",
            ZfsPropSet::FILESYSTEM_SNAPSHOT_READONLY,
        ),
        ("ZFS_SPACE_PROPERTIES", ZfsPropSet::SPACE),
        ("ZFS_VOLUME_PROPERTIES", ZfsPropSet::VOLUME),
        ("ZFS_VOLUME_READONLY_PROPERTIES", ZfsPropSet::VOLUME_READONLY),
        ("ZFS_VOLUME_SNAPSHOT_PROPERTIES", ZfsPropSet::VOLUME_SNAPSHOT),
        (
            "ZFS_VOLUME_SNAPSHOT_READONLY_PROPERTIES",
            ZfsPropSet::VOLUME_SNAPSHOT_READONLY,
        ),
    ];
    let pools = [
        ("ZPOOL_CLASS_SPACE", PoolPropSet::CLASS_SPACE),
        ("ZPOOL_PROPERTIES", PoolPropSet::PROPERTIES),
        ("ZPOOL_READONLY_PROPERTIES", PoolPropSet::READONLY),
        ("ZPOOL_SPACE", PoolPropSet::SPACE),
    ];
    let mut ours: Vec<String> = resources
        .iter()
        .map(|(name, set)| (name, kernel_indices(set.iter(), &resource::HIDDEN)))
        .chain(
            pools
                .iter()
                .map(|(name, set)| (name, kernel_indices(set.iter(), &pool::HIDDEN))),
        )
        .map(|(name, indices)| {
            let indices: Vec<String> = indices.iter().map(usize::to_string).collect();
            format!("{name} {}", indices.join(" ")).trim_end().to_owned()
        })
        .collect();
    ours.sort();
    let theirs: Vec<&str> = out.lines().collect();
    assert_eq!(ours, theirs);
}

#[test]
fn all_holds_every_property_of_its_class_and_no_bit_beyond() {
    assert!(ZfsPropSet::ALL.iter().eq(ZfsProp::ALL));
    assert_eq!(ZfsPropSet::ALL.len(), ZfsProp::ALL.len());
    assert!(PoolPropSet::ALL.iter().eq(PoolProp::ALL));
    assert_eq!(PoolPropSet::ALL.len(), PoolProp::ALL.len());
}
