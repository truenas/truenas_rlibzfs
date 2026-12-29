// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::ptr;
use std::sync::Mutex;

use truenas_rlibzfs::truenas_nvpair::NvList;
use truenas_rlibzfs::truenas_zfs_ioctl::Ioc;
use truenas_zfs_ioctl::testing::{list_of, name, put_nvlist, text as string};

use super::*;
use crate::pool::rlibzfs_pool_status;
use crate::testing::{errno, kernel, refusal, same, text, zeroed};

#[test]
fn a_search_looks_where_c_says_and_for_what_it_says() {
    let paths = [c"/dev/sda".as_ptr(), c"/files".as_ptr()];
    let given = [Path::new("/dev/sda"), Path::new("/files")];
    let everywhere = ImportablePoolsArgs::default();
    let sought = |c: rlibzfs_importable_pools_args, expected: ImportablePoolsArgs<'_>| {
        let same = unsafe { search(&raw const c, |args, _| Ok(*args == expected)) };
        assert!(same.unwrap(), "{expected:?}");
    };
    sought(zeroed(), everywhere);
    let c = rlibzfs_importable_pools_args {
        paths: paths.as_ptr(),
        num_paths: 2,
        pool_name: c"tank".as_ptr(),
        ..zeroed()
    };
    let expected = ImportablePoolsArgs {
        source: ImportSource::Paths(&given),
        pool: Some(PoolId::Name("tank")),
        ..everywhere
    };
    sought(c, expected);
    let c = rlibzfs_importable_pools_args {
        num_paths: 0,
        pool_name: ptr::null(),
        pool_guid: 7,
        ..c
    };
    let expected = ImportablePoolsArgs {
        source: ImportSource::Paths(&[]),
        pool: Some(PoolId::Guid(7)),
        ..everywhere
    };
    sought(c, expected);
    let c = rlibzfs_importable_pools_args {
        cache_file: c"/zpool.cache".as_ptr(),
        destroyed: MaybeUninit::new(true),
        ..zeroed()
    };
    let expected = ImportablePoolsArgs {
        source: ImportSource::CacheFile(Path::new("/zpool.cache")),
        destroyed: true,
        ..everywhere
    };
    sought(c, expected);
}

#[test]
fn a_search_in_two_places_or_for_two_pools_is_refused() {
    let path = c"/dev/sda".as_ptr();
    let refused = |c: rlibzfs_importable_pools_args| refusal(unsafe { search(&raw const c, |_, _| Ok(())) });
    let places = rlibzfs_importable_pools_args {
        paths: &path,
        num_paths: 1,
        cache_file: c"/zpool.cache".as_ptr(),
        ..zeroed()
    };
    assert_eq!(refused(places), "cache_file is given as well as paths");
    let pools = rlibzfs_importable_pools_args {
        pool_name: c"tank".as_ptr(),
        pool_guid: 7,
        ..zeroed()
    };
    assert_eq!(refused(pools), "pool_guid is given as well as a name");
}

fn config(guid: u64) -> NvList {
    let mut stats = vec![0u64; 48];
    stats[1] = 7;
    let root = list_of(&[
        ("type", string("root")),
        ("guid", guid.into()),
        ("vdev_stats", stats.into()),
    ]);
    list_of(&[
        ("version", 28u64.into()),
        ("name", string(&format!("pool{guid}"))),
        ("state", 1u64.into()),
        ("pool_guid", guid.into()),
        ("vdev_tree", root.into()),
    ])
}

type Imports = Arc<Mutex<Vec<(String, u64)>>>;

/// A handle on a kernel that can load `pool1` and `pool2`, what it imported, and a listing of both.
fn found(test: &str) -> (rlibzfs, Imports, *mut rlibzfs_importable_pools) {
    let imports = Imports::default();
    let log = Arc::clone(&imports);
    let zfs = kernel(move |ioc, cmd, src, dst| match ioc {
        Ioc::PoolConfigs => {
            cmd.zc_cookie = 1;
            put_nvlist(cmd, dst, &NvList::new())
        }
        Ioc::PoolTryimport => put_nvlist(cmd, dst, &NvList::unpack(src).unwrap()),
        Ioc::PoolImport => {
            log.lock().unwrap().push((name(cmd), cmd.zc_guid));
            put_nvlist(cmd, dst, &list_of(&[("load_info", NvList::new().into())]))
        }
        _ => put_nvlist(cmd, dst, &NvList::new()),
    });
    let pools = list_of(&[("pool1", config(1).into()), ("pool2", config(2).into())]);
    let cache = std::env::temp_dir().join(format!("rlibzfs-{}-{test}.cache", std::process::id()));
    std::fs::write(&cache, pools.pack_xdr().unwrap()).unwrap();
    let path = CString::new(cache.as_os_str().as_bytes()).unwrap();
    let args = rlibzfs_importable_pools_args {
        cache_file: path.as_ptr(),
        ..zeroed()
    };
    let list = unsafe { rlibzfs_importable_pools(&raw const zfs, &raw const args) };
    std::fs::remove_file(&cache).unwrap();
    assert!(!list.is_null());
    (zfs, imports, list)
}

#[test]
fn an_import_is_of_the_pool_that_the_listing_is_at() {
    let (zfs, imports, list) = found("at");
    for (pool, guid) in [("pool1", 1), ("pool2", 2)] {
        let item = unsafe { &*rlibzfs_importable_pools_read(list) };
        assert_eq!((text(item.name), item.guid), (Some(pool), guid));
        assert_eq!((text(item.config.name), item.config.guid), (Some(pool), guid));
        assert_eq!(item.health, rlibzfs_health::RLIBZFS_HEALTH_ONLINE);
        assert_eq!(
            item.status.status,
            rlibzfs_pool_status::RLIBZFS_POOL_STATUS_VERSION_OLDER
        );
        assert!(!item.status.action.is_null());
        let args = rlibzfs_import_pool_args { pool: item, ..zeroed() };
        assert_eq!(unsafe { rlibzfs_import_pool(&raw const zfs, &raw const args) }, 0);
    }
    assert!(unsafe { rlibzfs_importable_pools_read(list) }.is_null());
    assert_eq!(errno(), 0);
    unsafe { rlibzfs_importable_pools_close(list) };
    assert_eq!(
        *imports.lock().unwrap(),
        [("pool1".to_owned(), 1), ("pool2".to_owned(), 2)]
    );
}

#[test]
fn an_import_has_the_name_options_properties_and_features_that_c_gives() {
    let (_zfs, _, list) = found("args");
    let item = unsafe { rlibzfs_importable_pools_read(list) };
    let comment = rlibzfs_new_prop {
        name: c"comment".as_ptr(),
        text: c"x".as_ptr(),
        number: 0,
    };
    let feature = c"lz4_compress".as_ptr();
    let c = rlibzfs_import_pool_args {
        pool: item,
        props: &comment,
        num_props: 1,
        features: &feature,
        num_features: 1,
        ..zeroed()
    };
    let mut rust = ImportPoolArgs::new(unsafe { &*(*item).object.cast() });
    rust.set("comment", "x")
        .unwrap()
        .enable_feature("lz4_compress")
        .unwrap();
    same(unsafe { importing(&raw const c) }.unwrap(), &rust);
    for (temporary, name) in [(false, ImportName::New("lake")), (true, ImportName::Temporary("lake"))] {
        let c = rlibzfs_import_pool_args {
            new_name: c"lake".as_ptr(),
            temporary: MaybeUninit::new(temporary),
            force: MaybeUninit::new(temporary),
            allow_missing_log: MaybeUninit::new(!temporary),
            ..c
        };
        (rust.name, rust.force, rust.allow_missing_log) = (name, temporary, !temporary);
        same(unsafe { importing(&raw const c) }.unwrap(), &rust);
    }
    let nameless = rlibzfs_import_pool_args {
        temporary: MaybeUninit::new(true),
        ..c
    };
    assert_eq!(
        refusal(unsafe { importing(&raw const nameless) }),
        "temporary is given without a new name"
    );
    let own: rlibzfs_importable_pool = unsafe { std::mem::zeroed() };
    for pool in [ptr::null(), &raw const own] {
        let c = rlibzfs_import_pool_args { pool, ..c };
        assert_eq!(refusal(unsafe { importing(&raw const c) }), "pool is not given");
    }
    unsafe { rlibzfs_importable_pools_close(list) };
}
