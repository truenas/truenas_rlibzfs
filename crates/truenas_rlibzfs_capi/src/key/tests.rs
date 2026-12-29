// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use truenas_rlibzfs::ZfsProp;
use truenas_rlibzfs::truenas_nvpair::NvList;
use truenas_rlibzfs::truenas_zfs_ioctl::Ioc;
use truenas_zfs_ioctl::testing::{name, put_nvlist, secret_memory};

use super::*;
use crate::change::{rlibzfs_create_resource, rlibzfs_create_resource_args};
use crate::give::Numbered;
use crate::tables::rlibzfs_type;
use crate::testing::{entry, kernel, last, on_the_heap, refusal, text, zeroed};

static KEY: [u8; 32] = *b"0123456789abcdefghijklmnopqrstuv";
const FILE: *const c_char = c"file:///key".as_ptr();

fn new(key: Option<&'static [u8]>, location: *const c_char) -> rlibzfs_new_encryption {
    rlibzfs_new_encryption {
        format: MaybeUninit::new(rlibzfs_key_format::RLIBZFS_KEY_FORMAT_RAW),
        key: key.map_or(ptr::null(), |key| key.as_ptr().cast()),
        key_size: key.map_or(0, <[u8]>::len),
        location,
        ..zeroed()
    }
}

#[test]
fn a_key_that_c_gives_is_never_on_the_heap() {
    if !secret_memory() {
        return;
    }
    let sent = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&sent);
    let zfs = kernel(move |ioc, cmd, src, dst| match ioc {
        Ioc::ObjsetStats if name(cmd) == "tank/new" => Err(Errno::ENOENT),
        Ioc::ObjsetStats => {
            cmd.zc_objset_stats.dds_type = 2;
            let mut list = NvList::new();
            list.push("encryption", entry(8u64, Some("$local"))).unwrap();
            list.push("encryptionroot", entry(c"tank/a".to_owned(), None)).unwrap();
            list.push("keyformat", entry(1u64, None)).unwrap();
            put_nvlist(cmd, dst, &list)
        }
        Ioc::PoolGetProps => put_nvlist(cmd, dst, &NvList::new()),
        Ioc::LoadKey | Ioc::ChangeKey | Ioc::Create => {
            put_nvlist(cmd, dst, &NvList::new())?;
            count.fetch_add(usize::from(src.windows(32).any(|sent| sent == KEY)), Ordering::Relaxed);
            Ok(())
        }
        _ => Ok(()),
    });
    let zfs = &raw const zfs;
    let encryption = new(Some(&KEY), ptr::null());
    let load = rlibzfs_load_encryption_key_args {
        resource: c"tank/a".as_ptr(),
        key: encryption.key,
        key_size: encryption.key_size,
        ..zeroed()
    };
    let change = rlibzfs_change_encryption_key_args {
        resource: c"tank/a".as_ptr(),
        encryption,
    };
    let create = rlibzfs_create_resource_args {
        name: c"tank/new".as_ptr(),
        kind: MaybeUninit::new(rlibzfs_type::RLIBZFS_TYPE_FILESYSTEM),
        encryption: &raw const encryption,
        ..zeroed()
    };
    let works = |rc| assert_eq!(rc, 0, "{:?}", text(last().text));
    assert!(on_the_heap(&KEY, || drop(KEY.to_vec())));
    assert!(!on_the_heap(&KEY, || unsafe {
        works(rlibzfs_load_encryption_key(zfs, &raw const load));
        works(rlibzfs_check_encryption_key(zfs, &raw const load, ptr::null_mut()));
        works(rlibzfs_change_encryption_key(zfs, &raw const change));
        works(rlibzfs_create_resource(zfs, &raw const create));
    }));
    assert_eq!(sent.load(Ordering::Relaxed), 4);
}

#[test]
fn a_key_comes_from_memory_or_from_a_file_but_not_from_both() {
    if !secret_memory() {
        return;
    }
    let source = |given: rlibzfs_new_encryption| {
        let key: NewKey<'_> = unsafe { given.take() }.unwrap();
        match key.encryption().key {
            NewKeySource::Key(secret) => format!("the key {:?}", secret.as_bytes()),
            NewKeySource::Location(location) => location.to_owned(),
        }
    };
    assert_eq!(source(new(Some(&KEY[..2]), ptr::null())), "the key [48, 49]");
    assert_eq!(source(new(Some(&[]), ptr::null())), "the key []");
    assert_eq!(source(new(None, FILE)), "file:///key");
    let refused = |given: rlibzfs_new_encryption| refusal::<NewKey<'_>>(unsafe { given.take() });
    assert_eq!(refused(new(Some(&KEY), FILE)), "location is given as well as a key");
    assert_eq!(refused(new(None, ptr::null())), "key is not given");
    let sized = rlibzfs_new_encryption {
        key_size: 32,
        ..new(None, ptr::null())
    };
    assert_eq!(refused(sized), "key is not given");
}

#[test]
fn a_new_passphrase_has_the_least_iterations_unless_c_gives_more() {
    let iterations = |pbkdf2_iterations| {
        let given = rlibzfs_new_encryption {
            pbkdf2_iterations,
            ..new(None, FILE)
        };
        let key: NewKey<'_> = unsafe { given.take() }.unwrap();
        key.encryption().pbkdf2_iterations
    };
    assert_eq!(iterations(0), 1_300_000);
    assert_eq!(iterations(2_000_000), 2_000_000);
}

#[test]
fn a_key_format_has_the_number_of_its_keyformat() {
    for &(format, number) in KeyFormat::VALUES {
        let name = format!("{format:?}").to_lowercase();
        assert_eq!(
            ZfsProp::Keyformat.desc().index_value(&name),
            Some(number.into()),
            "{name}"
        );
    }
}
