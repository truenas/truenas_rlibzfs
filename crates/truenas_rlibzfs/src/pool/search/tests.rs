// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileExt, symlink};
use std::sync::{Arc, Mutex};

use truenas_zfs_ioctl::Errno;
use truenas_zfs_ioctl::testing::{list_of, put_nvlist, text as string};

use super::*;
use crate::pool::PoolState;
use crate::pool::import::ImportError;

const KERNEL_HOST: u64 = 0x4e57;

fn with_stats(mut config: NvList) -> NvList {
    let Some(NvValue::Nvlist(root)) = config.get_mut("vdev_tree") else {
        panic!("{config:?}");
    };
    let mut stats = vec![0u64; 48];
    stats[1] = 7;
    root.push("vdev_stats", stats).unwrap();
    config
}

fn kernel(
    imported: u64,
    describe: impl Fn(NvList) -> Result<NvList, Errno> + Send + Sync + 'static,
) -> (Zfs, Arc<Mutex<Vec<NvList>>>) {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let zfs = Zfs::fake(move |ioc, cmd, src, dst| match ioc {
        Ioc::PoolConfigs => {
            cmd.zc_cookie = 1;
            let pool = list_of(&[("pool_guid", imported.into())]);
            put_nvlist(cmd, dst, &list_of(&[("imported", pool.into())]))
        }
        Ioc::PoolTryimport => {
            let config = NvList::unpack(src).unwrap();
            seen.lock().unwrap().push(config.clone());
            put_nvlist(cmd, dst, &describe(config)?)
        }
        _ => panic!("unexpected {ioc}"),
    });
    (zfs, sent)
}

fn leaf(guid: u64, path: &str) -> NvList {
    list_of(&[
        ("type", string("file")),
        ("id", 0u64.into()),
        ("guid", guid.into()),
        ("path", string(path)),
    ])
}

fn top(id: u64, guid: u64, children: Vec<NvList>) -> NvList {
    list_of(&[
        ("type", string("mirror")),
        ("id", id.into()),
        ("guid", guid.into()),
        ("children", children.into()),
    ])
}

fn label(pool: (&str, u64), txg: u64, guid: u64, top: NvList) -> NvList {
    list_of(&[
        ("version", 5000u64.into()),
        ("name", string(pool.0)),
        ("pool_guid", pool.1.into()),
        ("state", 1u64.into()),
        ("txg", txg.into()),
        ("guid", guid.into()),
        ("top_guid", number(&top, "guid").unwrap().into()),
        ("vdev_tree", top.into()),
    ])
}

fn one_disk_pool(name: &str, guid: u64) -> NvList {
    label(
        (name, guid),
        4,
        guid + 1,
        top(0, guid + 2, vec![leaf(guid + 1, "/old")]),
    )
}

fn with(mut list: NvList, pairs: &[(&str, NvValue)]) -> NvList {
    for (name, value) in pairs {
        list.add(name, value.clone()).unwrap();
    }
    list
}

fn write_device(path: &Path, label: &NvList) {
    let file = File::create(path).unwrap();
    file.set_len(SPA_MINDEVSIZE).unwrap();
    file.write_all_at(&label.pack_xdr().unwrap(), 16 << 10).unwrap();
}

fn found(zfs: &Zfs, args: &ImportablePoolsArgs<'_>) -> Vec<ImportablePool> {
    zfs.importable_pools(args).unwrap().map(Result::unwrap).collect()
}

fn names(pools: &[ImportablePool]) -> Vec<&str> {
    pools.iter().map(ImportablePool::name).collect()
}

#[test]
fn a_stale_label_describes_neither_the_pool_nor_a_vdev_that_a_newer_one_describes() {
    let dir = truenas_ros::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    let path = |name: &str| at(name).to_str().unwrap().to_owned();
    let newest = with(
        label(
            ("new", 7),
            10,
            21,
            top(0, 20, vec![leaf(21, "/gone"), leaf(22, "/lost")]),
        ),
        &[("vdev_children", 4u64.into()), ("hole_array", vec![2u64].into())],
    );
    let stale = with(
        label(("old", 7), 5, 22, top(0, 20, vec![leaf(22, "/lost")])),
        &[("vdev_children", 2u64.into()), ("comment", string("stale"))],
    );
    let other_top = label(("old", 7), 6, 31, top(1, 30, vec![leaf(31, "/other")]));
    for (name, label) in [("a", &stale), ("b", &newest), ("c", &other_top)] {
        write_device(&at(name), label);
    }
    let (zfs, sent) = kernel(1, |config| Ok(with_stats(config)));
    let args = ImportablePoolsArgs {
        source: ImportSource::Paths(&[dir.path()]),
        ..ImportablePoolsArgs::default()
    };
    assert_eq!(names(&found(&zfs, &args)), ["new"]);
    let placeholder =
        |kind: &str, id: u64| list_of(&[("type", string(kind)), ("id", id.into()), ("guid", 0u64.into())]);
    let root = list_of(&[
        ("type", string("root")),
        ("id", 0u64.into()),
        ("guid", 7u64.into()),
        (
            "children",
            vec![
                top(0, 20, vec![leaf(21, &path("b")), leaf(22, &path("a"))]),
                top(1, 30, vec![leaf(31, &path("c"))]),
                placeholder("hole", 2),
                placeholder("missing", 3),
            ]
            .into(),
        ),
    ]);
    let expected = list_of(&[
        ("version", 5000u64.into()),
        ("pool_guid", 7u64.into()),
        ("name", string("new")),
        ("state", 1u64.into()),
        ("vdev_children", 4u64.into()),
        ("hole_array", vec![2u64].into()),
        ("vdev_tree", root.into()),
    ]);
    assert_eq!(*sent.lock().unwrap(), [expected]);
}

#[test]
fn a_label_that_lacks_what_zfs_writes_or_counts_too_many_vdevs_describes_no_pool() {
    let whole = || one_disk_pool("tank", 7);
    let found = |label: NvList| {
        let found = Labelled {
            label,
            copies: 4,
            entries: Vec::new(),
        };
        assemble(vec![found]).0.len()
    };
    assert_eq!(found(whole()), 1);
    for name in [
        "version",
        "name",
        "pool_guid",
        "state",
        "txg",
        "guid",
        "top_guid",
        "vdev_tree",
    ] {
        let mut label = whole();
        label.remove(name);
        assert_eq!(found(label), 0, "{name}");
        assert_eq!(found(with(whole(), &[(name, NvValue::Boolean)])), 0, "{name}");
    }
    assert_eq!(found(with(whole(), &[("txg", 0u64.into())])), 0);
    for (count, pools) in [(MAX_TOP_LEVEL, 1), (MAX_TOP_LEVEL + 1, 0), (u64::MAX, 0)] {
        assert_eq!(
            found(with(whole(), &[("vdev_children", count.into())])),
            pools,
            "{count}"
        );
    }
    for (id, pools) in [(MAX_TOP_LEVEL - 1, 1), (MAX_TOP_LEVEL, 0), (u64::MAX, 0)] {
        assert_eq!(found(label(("tank", 7), 4, 8, top(id, 9, Vec::new()))), pools, "{id}");
    }
}

#[test]
fn a_vdev_keeps_its_path_if_the_search_found_it_there_and_else_gets_the_one_with_the_most_labels_found_first() {
    let name = |path: &str, copies: usize, order: usize| Name {
        path: CString::new(path).unwrap(),
        copies,
        order,
    };
    let path = |own: &str, known: Vec<Name>| {
        let mut vdev = top(0, 1, vec![leaf(5, own), leaf(6, "/unseen")]);
        fix_paths(&mut vdev, &Names::from([(5, known)]));
        let Some(NvValue::NvlistArray(children)) = vdev.get("children") else {
            panic!()
        };
        assert_eq!(text(&children[1], "path"), Some("/unseen"));
        text(&children[0], "path").unwrap().to_owned()
    };
    let known = || vec![name("/c", 4, 1), name("/b", 4, 0), name("/a", 2, 0), name("/d", 4, 0)];
    assert_eq!(path("/a", known()), "/a");
    assert_eq!(path("/c", known()), "/c");
    assert_eq!(path("/gone", known()), "/b");
    assert_eq!(path("/gone", vec![name("/c", 4, 1), name("/a", 2, 0)]), "/c");
    assert_eq!(path("/gone", Vec::new()), "/gone");
}

#[test]
fn a_disk_found_elsewhere_loses_the_place_it_had_and_a_partition_its_device_id() {
    let place = [
        ("devid", string("ata-disk")),
        ("phys_path", string("pci-0")),
        ("vdev_enc_sysfs_path", string("/sys/slot")),
    ];
    for (kind, whole, left) in [
        ("disk", Some(1u64), &["devid"][..]),
        ("disk", Some(0), &[]),
        ("disk", None, &[]),
        ("file", None, &["devid", "phys_path", "vdev_enc_sysfs_path"]),
    ] {
        let mut disk = with(leaf(5, "/old"), &[("type", string(kind))]);
        if let Some(whole) = whole {
            disk.push("whole_disk", whole).unwrap();
        }
        let mut disk = with(disk, &place);
        let new = Name {
            path: c"/new".to_owned(),
            copies: 4,
            order: 0,
        };
        fix_paths(&mut disk, &Names::from([(5, vec![new])]));
        let kept: Vec<&str> = place
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| disk.contains(name))
            .collect();
        assert_eq!(
            (text(&disk, "path"), kept.as_slice()),
            (Some("/new"), left),
            "{kind} {whole:?}"
        );
    }
}

#[test]
fn a_search_for_one_pool_still_finds_where_its_spares_and_cache_devices_are() {
    let dir = truenas_ros::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name);
    write_device(&at("a"), &one_disk_pool("tank", 7));
    write_device(&at("b"), &one_disk_pool("lake", 70));
    for (name, guid, state) in [("spare", 100u64, 3u64), ("cache", 200, 4)] {
        write_device(&at(name), &list_of(&[("guid", guid.into()), ("state", state.into())]));
    }
    let (zfs, _) = kernel(1, |config| {
        let mut config = with_stats(config);
        if let Some(NvValue::Nvlist(root)) = config.get_mut("vdev_tree") {
            root.push("spares", vec![leaf(100, "/moved"), leaf(300, "/unseen")])
                .unwrap();
            root.push("l2cache", vec![leaf(200, "/moved")]).unwrap();
        }
        Ok(config)
    });
    for wanted in [PoolId::Name("tank"), PoolId::Guid(7)] {
        let found = found(
            &zfs,
            &ImportablePoolsArgs {
                source: ImportSource::Paths(&[dir.path()]),
                pool: Some(wanted),
                destroyed: false,
            },
        );
        assert_eq!(names(&found), ["tank"], "{wanted:?}");
        let config = found[0].config();
        let paths = |vdevs: &[crate::Vdev]| vdevs.iter().filter_map(|vdev| vdev.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&config.spares), [at("spare"), PathBuf::from("/unseen")]);
        assert_eq!(paths(&config.l2cache), [at("cache")]);
        assert_eq!(PoolConfig::new(Ioc::PoolTryimport, &found[0].raw).unwrap(), *config);
    }
}

#[test]
fn a_pool_that_is_imported_or_destroyed_is_left_out_and_the_destroyed_one_is_found_when_asked_for() {
    let dir = truenas_ros::tempdir().unwrap();
    let destroyed = with(one_disk_pool("gone", 30), &[("state", 2u64.into())]);
    for (name, label) in [
        ("a", one_disk_pool("tank", 10)),
        ("b", one_disk_pool("here", 20)),
        ("c", destroyed),
    ] {
        write_device(&dir.path().join(name), &label);
    }
    let (zfs, _) = kernel(20, |config| Ok(with_stats(config)));
    let mut args = ImportablePoolsArgs {
        source: ImportSource::Paths(&[dir.path()]),
        ..ImportablePoolsArgs::default()
    };
    assert_eq!(names(&found(&zfs, &args)), ["tank"]);
    args.destroyed = true;
    let found = found(&zfs, &args);
    assert_eq!(names(&found), ["tank", "gone"]);
    assert_eq!(found[1].config().state, PoolState::Destroyed);
}

#[test]
fn the_host_is_the_one_in_the_labels_and_not_the_one_the_kernel_fills_in() {
    let dir = truenas_ros::tempdir().unwrap();
    let host = [("hostid", 0x99u64.into()), ("hostname", string("nas"))];
    write_device(&dir.path().join("a"), &with(one_disk_pool("known", 10), &host));
    write_device(&dir.path().join("b"), &one_disk_pool("unknown", 20));
    let (zfs, _) = kernel(1, |config| {
        let host = [("hostid", KERNEL_HOST.into()), ("hostname", string("this"))];
        Ok(with(with_stats(config), &host))
    });
    let found = found(
        &zfs,
        &ImportablePoolsArgs {
            source: ImportSource::Paths(&[dir.path()]),
            ..ImportablePoolsArgs::default()
        },
    );
    let hosts = found
        .iter()
        .map(|pool| (pool.config().hostid, pool.config().hostname.as_deref()));
    assert_eq!(hosts.collect::<Vec<_>>(), [(Some(0x99), Some("nas")), (None, None)]);
}

#[test]
fn a_pool_the_kernel_cannot_describe_is_an_error_and_the_next_one_still_comes() {
    let dir = truenas_ros::tempdir().unwrap();
    for (at, name) in ["bad", "bare", "good"].into_iter().enumerate() {
        let label = one_disk_pool(name, 10 * (at as u64 + 1));
        write_device(&dir.path().join(name), &label);
    }
    let (zfs, _) = kernel(1, |config| match text(&config, "name") {
        Some("bad") => Err(Errno::EINVAL),
        Some("bare") => Ok(config),
        _ => Ok(with_stats(config)),
    });
    let args = ImportablePoolsArgs {
        source: ImportSource::Paths(&[dir.path()]),
        ..ImportablePoolsArgs::default()
    };
    let mut pools = zfs.importable_pools(&args).unwrap();
    assert_eq!(pools.size_hint(), (3, Some(3)));
    match pools.next() {
        Some(Err(Error::Import { pool, reason })) => {
            assert_eq!((pool.as_str(), reason), ("bad", ImportError::BadConfig))
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(pools.next(), Some(Err(Error::BadReply { .. }))));
    assert_eq!(pools.next().unwrap().unwrap().name(), "good");
    assert!(pools.next().is_none());
}

#[test]
fn a_cache_file_names_itself_in_each_of_its_pools_and_anything_else_is_not_one() {
    let dir = truenas_ros::tempdir().unwrap();
    let cache = dir.path().join("zpool.cache");
    let config = |guid: u64| {
        let root = list_of(&[("type", string("root")), ("guid", guid.into())]);
        let name = string(&format!("pool{guid}"));
        list_of(&[
            ("version", 5000u64.into()),
            ("name", name),
            ("state", 0u64.into()),
            ("pool_guid", guid.into()),
            ("vdev_tree", root.into()),
        ])
    };
    let pools = list_of(&[("pool1", config(1).into()), ("pool2", config(2).into())]);
    std::fs::write(&cache, pools.pack_xdr().unwrap()).unwrap();
    let (zfs, sent) = kernel(9, |config| Ok(with_stats(config)));
    let search = |path: &Path, pool| {
        let args = ImportablePoolsArgs {
            source: ImportSource::CacheFile(path),
            pool,
            destroyed: false,
        };
        zfs.importable_pools(&args)
            .map(|pools| pools.map(Result::unwrap).map(|pool| pool.guid()).collect::<Vec<_>>())
    };
    assert_eq!(search(&cache, None).unwrap(), [1, 2]);
    assert_eq!(search(&cache, Some(PoolId::Name("pool2"))).unwrap(), [2]);
    assert_eq!(search(&cache, Some(PoolId::Guid(1))).unwrap(), [1]);
    let own = [("cachefile", string(cache.to_str().unwrap()))];
    assert_eq!(
        sent.lock().unwrap()[..2],
        [with(config(1), &own), with(config(2), &own)]
    );
    let not_pools = list_of(&[("pool1", 1u64.into())]).pack_xdr().unwrap();
    for bytes in [&b""[..], b"not a cache file", &not_pools] {
        std::fs::write(&cache, bytes).unwrap();
        match search(&cache, None) {
            Err(Error::PoolSearch { path, source }) => {
                assert_eq!((path, source.kind()), (cache.clone(), io::ErrorKind::InvalidData));
            }
            other => panic!("{other:?}"),
        }
    }
    let missing = search(&dir.path().join("none"), None).unwrap_err();
    assert_eq!(missing.errno(), Some(Errno::ENOENT));
    assert!(matches!(search(dir.path(), None), Err(Error::PoolSearch { .. })));
}

const ENOTDIR: Errno = Errno(20);
const ELOOP: Errno = Errno(40);

#[test]
fn a_path_that_does_not_exist_is_passed_over_and_one_that_cannot_be_followed_is_an_error() {
    let dir = truenas_ros::tempdir().unwrap();
    let device = dir.path().join("device");
    write_device(&device, &one_disk_pool("tank", 7));
    let (zfs, _) = kernel(1, |config| Ok(with_stats(config)));
    let search = |paths: &[&Path]| {
        let args = ImportablePoolsArgs {
            source: ImportSource::Paths(paths),
            ..ImportablePoolsArgs::default()
        };
        zfs.importable_pools(&args).map(Iterator::count)
    };
    assert_eq!(search(&[&dir.path().join("none"), &device]).unwrap(), 1);
    assert_eq!(search(&[]).unwrap(), 0);
    let opened = File::open(dir.path()).unwrap();
    let magic_link = PathBuf::from(format!("/proc/self/fd/{}", opened.as_raw_fd()));
    let failed = [
        (device.join("below"), ENOTDIR),
        (magic_link.clone(), ELOOP),
        (magic_link.join("device"), ELOOP),
    ];
    for (given, errno) in failed {
        match search(&[&given, &device]) {
            Err(e @ Error::PoolSearch { .. }) => {
                assert_eq!(e.errno(), Some(errno), "{given:?}");
                assert!(matches!(e, Error::PoolSearch { path, .. } if path == given));
            }
            other => panic!("{given:?}: {other:?}"),
        }
    }
}

#[test]
fn a_device_keeps_the_link_it_was_found_by_beneath_the_real_path_of_its_directory() {
    let dir = truenas_ros::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::create_dir(real.join("below")).unwrap();
    symlink(&real, dir.path().join("link")).unwrap();
    write_device(&dir.path().join("elsewhere"), &one_disk_pool("tank", 7));
    symlink("../elsewhere", real.join("by-id")).unwrap();
    let small = real.join("a-file-too-small-for-a-vdev");
    write_device(&small, &one_disk_pool("small", 70));
    File::options()
        .write(true)
        .open(&small)
        .unwrap()
        .set_len(SPA_MINDEVSIZE - 1)
        .unwrap();
    let (zfs, _) = kernel(1, |config| Ok(with_stats(config)));
    for given in [dir.path().join("link"), dir.path().join("link/by-id")] {
        let found = found(
            &zfs,
            &ImportablePoolsArgs {
                source: ImportSource::Paths(&[&given]),
                ..ImportablePoolsArgs::default()
            },
        );
        assert_eq!(names(&found), ["tank"]);
        let paths: Vec<_> = found[0]
            .config()
            .vdev_tree
            .iter()
            .filter_map(|vdev| vdev.path.clone())
            .collect();
        assert_eq!(paths, [real.join("by-id")], "{given:?}");
    }
}
