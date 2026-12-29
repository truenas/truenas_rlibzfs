// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ptr;

use truenas_rlibzfs::NewValue;

use super::*;
use crate::take::all;
use crate::testing::{refusal, same, zeroed};

const TEXT: rlibzfs_new_prop = rlibzfs_new_prop {
    name: c"compression".as_ptr(),
    text: c"zstd".as_ptr(),
    number: 1,
};
const NUMBER: rlibzfs_new_prop = rlibzfs_new_prop {
    name: c"recordsize".as_ptr(),
    text: ptr::null(),
    number: 65536,
};

#[test]
fn a_value_is_a_number_only_without_a_text() {
    let props = [TEXT, NUMBER];
    let taken: Vec<(&str, NewValue)> = unsafe { all(props.as_ptr(), props.len()) }.unwrap();
    same(
        taken,
        [
            ("compression", NewValue::from("zstd")),
            ("recordsize", NewValue::Number(65536)),
        ],
    );
    let props = [TEXT, rlibzfs_new_prop { ..zeroed() }];
    assert_eq!(
        refusal(unsafe { all(props.as_ptr(), props.len()) }),
        "[1].name is not given"
    );
}

#[test]
fn a_creation_has_the_options_and_properties_that_c_sets() {
    let c = rlibzfs_create_resource_args {
        name: c"tank/a".as_ptr(),
        kind: MaybeUninit::new(rlibzfs_type::RLIBZFS_TYPE_VOLUME),
        size: 1 << 20,
        props: &TEXT,
        num_props: 1,
        ..zeroed()
    };
    let mut rust = CreateResourceArgs::new("tank/a", NewResource::Volume { size: 1 << 20 });
    rust.set("compression", "zstd").unwrap();
    for (parents, mount) in [(true, false), (false, true)] {
        let c = rlibzfs_create_resource_args {
            parents: MaybeUninit::new(parents),
            mount: MaybeUninit::new(mount),
            ..c
        };
        (rust.parents, rust.mount) = (parents, mount);
        same(unsafe { creation(c, None) }.unwrap(), &rust);
    }
}

#[test]
fn a_creation_of_no_type_or_of_a_filesystem_with_a_size_is_refused() {
    let refused = |kind, size| {
        let args = rlibzfs_create_resource_args {
            name: c"tank/a".as_ptr(),
            kind,
            size,
            ..zeroed()
        };
        refusal(unsafe { creation(args, None) })
    };
    assert_eq!(refused(zeroed(), 0), "kind is 0, which it cannot be");
    assert_eq!(
        refused(MaybeUninit::new(rlibzfs_type::RLIBZFS_TYPE_SNAPSHOT), 0),
        "kind is neither a filesystem nor a volume"
    );
    assert_eq!(
        refused(MaybeUninit::new(rlibzfs_type::RLIBZFS_TYPE_FILESYSTEM), 1),
        "size is given for a filesystem, which has none"
    );
}

#[test]
fn a_clone_has_the_options_and_properties_that_c_sets() {
    let c = rlibzfs_clone_snapshot_args {
        snapshot: c"tank/a@1".as_ptr(),
        target: c"tank/b".as_ptr(),
        props: &NUMBER,
        num_props: 1,
        ..zeroed()
    };
    let mut rust = CloneSnapshotArgs::new("tank/a@1", "tank/b");
    rust.set("recordsize", 65536).unwrap();
    for (parents, mount) in [(true, false), (false, true)] {
        let c = rlibzfs_clone_snapshot_args {
            parents: MaybeUninit::new(parents),
            mount: MaybeUninit::new(mount),
            ..c
        };
        (rust.parents, rust.mount) = (parents, mount);
        same(unsafe { cloning(&raw const c) }.unwrap(), &rust);
    }
}

#[test]
fn mounts_follow_a_property_unless_c_says_otherwise() {
    let mut rust = SetResourcePropertiesArgs::new("tank/a");
    rust.set("compression", "zstd").unwrap();
    for no_remount in [false, true] {
        let c = rlibzfs_set_resource_properties_args {
            resource: c"tank/a".as_ptr(),
            props: &TEXT,
            num_props: 1,
            no_remount: MaybeUninit::new(no_remount),
        };
        rust.remount = !no_remount;
        same(unsafe { setting(&raw const c) }.unwrap(), &rust);
    }
}
