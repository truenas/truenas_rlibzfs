// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::error::rlibzfs_code;
use crate::testing::{last, slice, text, texts};

fn check<P: Property>(class: rlibzfs_property_class) {
    let class = MaybeUninit::new(class);
    let mut count = 0;
    let first = unsafe { rlibzfs_property_descs(class, &raw mut count) };
    let given = slice(first, count);
    assert_eq!(count, P::all().len());
    for (given, prop) in given.iter().zip(P::all()) {
        let desc = prop.desc();
        let values = slice(given.values, given.num_values);
        let values: Vec<_> = values.iter().map(|v| (text(v.name).unwrap(), v.value)).collect();
        let expected: Vec<_> = desc.values.iter().map(|v| (v.name, v.value)).collect();
        assert_eq!(text(given.name), Some(desc.name));
        assert_eq!(given.prop_type as u32, 1 + desc.prop_type as u32, "{}", desc.name);
        assert_eq!(given.attr as u32, 1 + desc.attr as u32, "{}", desc.name);
        assert_eq!(given.default_number, desc.default_number, "{}", desc.name);
        assert_eq!(text(given.default_string), desc.default_string, "{}", desc.name);
        assert_eq!(given.types, desc.types.bits(), "{}", desc.name);
        assert_eq!(values, expected, "{}", desc.name);
        let name = std::ffi::CString::new(desc.name).unwrap();
        assert!(std::ptr::eq(
            unsafe { rlibzfs_property_desc(class, name.as_ptr()) },
            given
        ));
    }
}

#[test]
fn each_property_has_its_own_description_under_its_name() {
    check::<ZfsProp>(rlibzfs_property_class::RLIBZFS_PROPERTY_CLASS_RESOURCE);
    check::<PoolProp>(rlibzfs_property_class::RLIBZFS_PROPERTY_CLASS_POOL);
    check::<VdevProp>(rlibzfs_property_class::RLIBZFS_PROPERTY_CLASS_VDEV);
}

#[test]
fn a_property_of_another_class_is_unknown() {
    let class = MaybeUninit::new(rlibzfs_property_class::RLIBZFS_PROPERTY_CLASS_POOL);
    assert!(unsafe { rlibzfs_property_desc(class, c"mountpoint".as_ptr()) }.is_null());
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_PROPERTY_UNKNOWN);
    assert_eq!(text(last().subject), Some("mountpoint"));
}

#[test]
fn every_set_of_the_enum_has_the_names_of_its_own_set() {
    use rlibzfs_property_set::*;
    let sets = [
        (RLIBZFS_SET_FILESYSTEM, resource_set(ZfsPropSet::FILESYSTEM)),
        (
            RLIBZFS_SET_FILESYSTEM_READONLY,
            resource_set(ZfsPropSet::FILESYSTEM_READONLY),
        ),
        (
            RLIBZFS_SET_FILESYSTEM_SNAPSHOT,
            resource_set(ZfsPropSet::FILESYSTEM_SNAPSHOT),
        ),
        (
            RLIBZFS_SET_FILESYSTEM_SNAPSHOT_READONLY,
            resource_set(ZfsPropSet::FILESYSTEM_SNAPSHOT_READONLY),
        ),
        (RLIBZFS_SET_VOLUME, resource_set(ZfsPropSet::VOLUME)),
        (RLIBZFS_SET_VOLUME_READONLY, resource_set(ZfsPropSet::VOLUME_READONLY)),
        (RLIBZFS_SET_VOLUME_SNAPSHOT, resource_set(ZfsPropSet::VOLUME_SNAPSHOT)),
        (
            RLIBZFS_SET_VOLUME_SNAPSHOT_READONLY,
            resource_set(ZfsPropSet::VOLUME_SNAPSHOT_READONLY),
        ),
        (RLIBZFS_SET_SPACE, resource_set(ZfsPropSet::SPACE)),
        (RLIBZFS_SET_ENCRYPTION, resource_set(EncryptionInfo::PROPS)),
        (RLIBZFS_SET_POOL, pool_set(PoolPropSet::PROPERTIES)),
        (RLIBZFS_SET_POOL_READONLY, pool_set(PoolPropSet::READONLY)),
        (RLIBZFS_SET_POOL_CLASS_SPACE, pool_set(PoolPropSet::CLASS_SPACE)),
        (RLIBZFS_SET_POOL_SPACE, pool_set(PoolPropSet::SPACE)),
    ];
    for (set, names) in &sets {
        let mut count = 0;
        let given = unsafe { rlibzfs_property_set_names(MaybeUninit::new(*set), &raw mut count) };
        assert_eq!(texts(given, count), *names, "{set:?}");
    }
    let header = include_str!("../../include/truenas_rlibzfs/base.h");
    let (_, body) = header.split_once("enum rlibzfs_property_set {").unwrap();
    let (body, _) = body.split_once('}').unwrap();
    let numbers: Vec<u32> = body
        .lines()
        .filter_map(|line| line.split_once(" = "))
        .map(|(_, number)| number.trim_end_matches(',').parse().unwrap())
        .collect();
    assert_eq!(sets.map(|(set, _)| set as u32).as_slice(), numbers);
}

#[test]
fn a_name_is_checked_for_the_type_that_it_is_for() {
    let check = |kind| unsafe { rlibzfs_check_resource_name(c"tank/a@b".as_ptr(), MaybeUninit::new(kind)) };
    assert_eq!(check(rlibzfs_type::RLIBZFS_TYPE_SNAPSHOT), 0);
    assert_eq!(check(rlibzfs_type::RLIBZFS_TYPE_FILESYSTEM), -1);
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_RESOURCE_BAD_NAME);
    assert_eq!(text(last().subject), Some("tank/a@b"));
    assert_eq!(unsafe { rlibzfs_check_pool_name(c"mirror".as_ptr()) }, -1);
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_POOL_BAD_NAME);
}
