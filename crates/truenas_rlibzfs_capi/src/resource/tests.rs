// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ptr;

use truenas_rlibzfs::truenas_nvpair::NvList;
use truenas_rlibzfs::truenas_zfs_ioctl::Ioc;
use truenas_rlibzfs::{Errno, ZfsProp};
use truenas_zfs_ioctl::testing::{name, put_nvlist};

use super::*;
use crate::error::rlibzfs_code;
use crate::props::{rlibzfs_find_prop, rlibzfs_source};
use crate::testing::{entry, errno, kernel, last, text, zeroed};

const DMU_OST_ZFS: u32 = 2;

fn encrypted_clone() -> rlibzfs {
    kernel(|ioc, cmd, _, dst| match (ioc, name(cmd).as_str()) {
        (Ioc::ObjsetStats, "tank/a") => {
            let stats = &mut cmd.zc_objset_stats;
            stats.dds_type = DMU_OST_ZFS;
            stats.dds_guid = 11;
            stats.dds_creation_txg = 12;
            stats.dds_num_clones = 13;
            stats.dds_inconsistent = 1;
            for (place, byte) in stats.dds_origin.iter_mut().zip(b"tank/b@1") {
                *place = *byte;
            }
            let mut list = NvList::new();
            let mut push = |name: &str, entry| list.push(name, entry).unwrap();
            push("used", entry(21u64, None));
            push("encryption", entry(8u64, Some("$local")));
            push("encryptionroot", entry(c"tank/a".to_owned(), None));
            push("keylocation", entry(c"prompt".to_owned(), Some("tank/a")));
            push("keystatus", entry(2u64, None));
            push("org:mine", entry(c"yes".to_owned(), Some("tank")));
            put_nvlist(cmd, dst, &list)
        }
        (Ioc::ObjsetRecvdProps, "tank/a") => {
            let mut list = NvList::new();
            list.push("compression", entry(1u64, Some("$recvd"))).unwrap();
            put_nvlist(cmd, dst, &list)
        }
        _ => Err(Errno::ENOENT),
    })
}

#[test]
fn a_resource_has_each_part_where_the_header_says() {
    let zfs = encrypted_clone();
    let mut props = vec![c"used".as_ptr()];
    props.extend(EncryptionInfo::PROPS.iter().map(|prop| match prop {
        ZfsProp::Encryption => c"encryption".as_ptr(),
        ZfsProp::EncryptionRoot => c"encryptionroot".as_ptr(),
        ZfsProp::Keylocation => c"keylocation".as_ptr(),
        ZfsProp::Keystatus => c"keystatus".as_ptr(),
        other => panic!("{other}"),
    }));
    let args = rlibzfs_resource_args {
        name: c"tank/a".as_ptr(),
        props: props.as_ptr(),
        num_props: props.len(),
        want: RLIBZFS_RESOURCE_USER_PROPS | RLIBZFS_RESOURCE_RECEIVED,
        ..zeroed()
    };
    let resource = unsafe { rlibzfs_resource(&raw const zfs, &raw const args) };
    let read = unsafe { resource.as_ref() }.unwrap_or_else(|| panic!("{:?}", text(last().text)));
    assert_eq!(text(read.name), Some("tank/a"));
    assert_eq!(text(read.pool_name), Some("tank"));
    assert_eq!(read.kind, rlibzfs_type::RLIBZFS_TYPE_FILESYSTEM);
    let stats = &read.stats;
    assert_eq!((stats.guid, stats.creation_txg, stats.num_clones), (11, 12, 13));
    assert!(stats.inconsistent && !stats.is_snapshot && !stats.redacted);
    assert_eq!(
        unsafe { stats.objset_type.assume_init() },
        rlibzfs_objset_type::RLIBZFS_OBJSET_TYPE_FILESYSTEM
    );
    assert_eq!(text(stats.origin), Some("tank/b@1"));
    assert_eq!(read.mask, RLIBZFS_RESOURCE_USER_PROPS | RLIBZFS_RESOURCE_RECEIVED);
    let find = |props: *const rlibzfs_props, name: &std::ffi::CStr| unsafe {
        rlibzfs_find_prop(props, name.as_ptr()).as_ref().unwrap()
    };
    assert_eq!(find(&raw const read.props, c"used").number, 21);
    let mine = find(&raw const read.props, c"org:mine");
    assert_eq!((text(mine.text), text(mine.source_name)), (Some("yes"), Some("tank")));
    let received = find(read.received, c"compression");
    assert_eq!(received.source, rlibzfs_source::RLIBZFS_SOURCE_RECEIVED);
    let encryption = unsafe { read.encryption.as_ref() }.unwrap();
    assert_eq!(text(encryption.encryption_root), Some("tank/a"));
    assert_eq!(text(encryption.key_location), Some("prompt"));
    assert!(encryption.is_root && encryption.key_loaded);
    assert_eq!(text(read.mount_point), None);
    unsafe { crate::block::rlibzfs_free(resource.cast()) };
}

#[test]
fn a_name_that_nothing_has_is_an_answer_and_no_error() {
    let zfs = encrypted_clone();
    let exists = |name: &std::ffi::CStr| {
        let mut exists = false;
        let rc = unsafe { rlibzfs_resource_exists(&raw const zfs, name.as_ptr(), &raw mut exists) };
        (rc, exists)
    };
    assert_eq!(exists(c"tank/a"), (0, true));
    assert_eq!(exists(c"tank/c"), (0, false));
    assert_eq!(
        unsafe { rlibzfs_resource_exists(&raw const zfs, c"tank/a".as_ptr(), ptr::null_mut()) },
        0
    );
}

#[test]
fn a_flag_or_an_altroot_that_is_not_known_is_refused() {
    let zfs = encrypted_clone();
    let refused = |args: rlibzfs_resource_args| {
        assert!(unsafe { rlibzfs_resource(&raw const zfs, &raw const args) }.is_null());
        assert_eq!(errno(), Errno::EINVAL.0);
        assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_CALL_ARGUMENT);
        text(last().text).unwrap()
    };
    let name = c"tank/a".as_ptr();
    assert_eq!(
        refused(rlibzfs_resource_args {
            name,
            want: 9,
            ..zeroed()
        }),
        "argument want has a flag that is not known: 0x9"
    );
    assert_eq!(
        refused(rlibzfs_resource_args {
            name,
            altroot: crate::give::state(3),
            ..zeroed()
        }),
        "argument altroot is 3, which it cannot be"
    );
    assert_eq!(refused(zeroed()), "argument name is not given");
}

#[test]
fn a_known_altroot_can_be_none() {
    let read = |known: *const c_char| unsafe {
        root_of(MaybeUninit::new(rlibzfs_altroot::RLIBZFS_ALTROOT_KNOWN), known).unwrap()
    };
    assert_eq!(read(c"/mnt".as_ptr()), Altroot::Known(Some("/mnt")));
    assert_eq!(read(ptr::null()), Altroot::Known(None));
    assert_eq!(unsafe { root_of(zeroed(), ptr::null()) }.unwrap(), Altroot::Cached);
}
