// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_rlibzfs::{ZfsProp, ZfsPropSet};

use super::*;
use crate::error::rlibzfs_code;
use crate::testing::{errno, last, slice, text, texts};

fn read(value: Value, source: Source, check: impl FnOnce(&rlibzfs_prop)) {
    let mut arena = Arena::default();
    check(&("name", &Prop { value, source }).give(&mut arena));
}

#[test]
fn each_kind_of_value_is_where_its_type_says() {
    use rlibzfs_value_type::*;
    read(Value::Number(5), Source::None, |prop| {
        assert_eq!((prop.value_type, prop.number), (RLIBZFS_VALUE_TYPE_NUMBER, 5));
        assert_eq!(text(prop.text), None);
    });
    read(Value::Index(2, Some("on")), Source::None, |prop| {
        assert_eq!((prop.value_type, prop.number), (RLIBZFS_VALUE_TYPE_INDEX, 2));
        assert_eq!(text(prop.text), Some("on"));
    });
    read(Value::Index(99, None), Source::None, |prop| {
        assert_eq!(text(prop.text), None)
    });
    read(Value::String("/mnt".into()), Source::None, |prop| {
        assert_eq!(
            (prop.value_type, prop.number),
            (RLIBZFS_VALUE_TYPE_STRING, RLIBZFS_NONE)
        );
        assert_eq!(text(prop.text), Some("/mnt"));
    });
    read(Value::Names(vec!["a".into(), "b".into()]), Source::None, |prop| {
        assert_eq!(prop.value_type, RLIBZFS_VALUE_TYPE_NAMES);
        assert_eq!(texts(prop.names, prop.num_names), ["a", "b"]);
    });
    read(Value::Guids(vec![7, 8]), Source::None, |prop| {
        assert_eq!(prop.value_type, RLIBZFS_VALUE_TYPE_GUIDS);
        assert_eq!(slice(prop.guids, prop.num_guids), [7, 8]);
    });
}

#[test]
fn each_source_is_told_apart_and_only_an_inherited_value_names_one() {
    use rlibzfs_source::*;
    let sources = [
        (Source::None, RLIBZFS_SOURCE_NONE, None),
        (Source::Default, RLIBZFS_SOURCE_DEFAULT, None),
        (Source::Temporary, RLIBZFS_SOURCE_TEMPORARY, None),
        (Source::Local, RLIBZFS_SOURCE_LOCAL, None),
        (Source::Inherited("tank".into()), RLIBZFS_SOURCE_INHERITED, Some("tank")),
        (Source::Received, RLIBZFS_SOURCE_RECEIVED, None),
    ];
    for (source, given, name) in sources {
        read(Value::Number(1), source, |prop| {
            assert_eq!((prop.source, text(prop.source_name)), (given, name));
        });
    }
}

#[test]
fn a_property_is_found_by_its_whole_name() {
    let mut arena = Arena::default();
    let number = |number| Prop {
        value: Value::Number(number),
        source: Source::None,
    };
    let (items, count) = array([("usedbysnapshots", &number(1)), ("used", &number(2))], &mut arena);
    let props = rlibzfs_props { items, count };
    let find = |props: *const rlibzfs_props, name: &CStr| unsafe { rlibzfs_find_prop(props, name.as_ptr()).as_ref() };
    assert_eq!(find(&raw const props, c"used").unwrap().number, 2);
    assert!(find(&raw const props, c"use").is_none());
    assert_eq!(errno(), 0);
    assert!(find(ptr::null(), c"used").is_none());
    assert_eq!(errno(), 0);
}

fn asked(props: &[*const c_char], all: bool) -> Result<ZfsPropSet, Fail> {
    unsafe { prop_set(props.as_ptr(), props.len(), MaybeUninit::new(all)) }
}

#[test]
fn a_read_asks_for_the_properties_that_it_names_or_for_all() {
    let set = asked(&[c"used".as_ptr(), c"type".as_ptr()], false).unwrap();
    assert_eq!(set, ZfsPropSet::of(&[ZfsProp::Used, ZfsProp::Type]));
    assert_eq!(asked(&[c"used".as_ptr()], true).unwrap(), ZfsPropSet::ALL);
    assert_eq!(asked(&[], false).unwrap(), ZfsPropSet::EMPTY);
}

#[test]
fn a_property_that_cannot_be_read_is_refused_by_its_name_or_its_place() {
    let refused = |props: &[*const c_char]| {
        crate::call::status(|| asked(props, false).map(drop));
        (last().code, text(last().subject).unwrap())
    };
    assert_eq!(
        refused(&[c"used".as_ptr(), c"size".as_ptr()]),
        (rlibzfs_code::RLIBZFS_E_PROPERTY_UNKNOWN, "size")
    );
    assert_eq!(
        refused(&[c"used".as_ptr(), ptr::null()]),
        (rlibzfs_code::RLIBZFS_E_CALL_ARGUMENT, "props[1]")
    );
    crate::call::status(|| {
        unsafe { prop_set::<ZfsProp, ZfsPropSet>(ptr::null(), 2, MaybeUninit::new(false)) }.map(drop)
    });
    assert_eq!(text(last().text), Some("argument props is not given"));
}
