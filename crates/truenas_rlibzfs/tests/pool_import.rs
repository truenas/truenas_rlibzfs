// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use common::{
    CliPool, Live, Loop, ScratchPool, as_root, as_user, live, logged, pool_names, refused_by, run, settings, vdev_tree,
    with_files, zfs_mounts,
};
use truenas_rlibzfs::{
    Altroot, CreateResourceArgs, Errno, Error, ExportPoolArgs, Health, ImportError, ImportName, ImportPoolArgs,
    ImportSource, ImportablePool, ImportablePoolsArgs, NewResource, PoolArgs, PoolId, PoolMask, PoolRefusal, PoolState,
    ResourceArgs, Vdev, VdevAux, VdevNameArgs, VdevState, Zfs, ZfsProp, ZfsPropSet, read_vdev_label,
};
use truenas_ros::mount::StatmountMask;

const O_EXCL: i32 = 0o200;

fn dir_of(files: &[String]) -> PathBuf {
    Path::new(&files[0]).parent().unwrap().to_owned()
}

fn search(zfs: &Zfs, args: &ImportablePoolsArgs<'_>) -> Vec<ImportablePool> {
    zfs.importable_pools(args).unwrap().map(Result::unwrap).collect()
}

fn in_dir(zfs: &Zfs, dir: &Path) -> ImportablePool {
    let args = ImportablePoolsArgs {
        source: ImportSource::Paths(&[dir]),
        ..ImportablePoolsArgs::default()
    };
    let mut found = search(zfs, &args);
    assert_eq!(found.len(), 1, "{dir:?}");
    found.remove(0)
}

#[test]
fn a_block_device_is_found_in_the_default_directories_and_by_a_path_that_nothing_holds() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (pool, files) = ScratchPool::files(&live, "loops", 2, "128M");
    let loops = [Loop::new(&files[0], "512"), Loop::new(&files[1], "4096")];
    let devices = loops.each_ref().map(|device| device.0.clone());
    let _guard = CliPool::create(&live, &pool, &["-o", "ashift=12"], &[&devices[0], &devices[1]]);
    run("zpool", &["export", &pool]);
    let named = ImportablePoolsArgs {
        pool: Some(PoolId::Name(&pool)),
        ..ImportablePoolsArgs::default()
    };
    let found = search(&live.zfs, &named);
    assert_eq!(found.len(), 1);
    let paths: Vec<_> = found[0]
        .config()
        .vdev_tree
        .iter()
        .filter_map(|vdev| vdev.path.clone())
        .collect();
    assert_eq!(paths, devices.each_ref().map(PathBuf::from));

    let other_path = Loop::new(&files[0], "512");
    let ways = [devices[0].as_str(), other_path.0.as_str()];
    let all = [ways[0], ways[1], &devices[1]].map(Path::new);
    let args = ImportablePoolsArgs {
        source: ImportSource::Paths(&all),
        ..named
    };
    for (held, free) in [(ways[0], ways[1]), (ways[1], ways[0])] {
        let _held = File::options().read(true).custom_flags(O_EXCL).open(held).unwrap();
        let found = search(&live.zfs, &args);
        assert_eq!(
            found[0].config().vdev_tree.children[0].path.as_deref(),
            Some(Path::new(free))
        );
        assert_eq!(found[0].health(), Health::Online);
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Listed {
    id: String,
    state: String,
    status: String,
    action: String,
    see: String,
    comment: String,
    config: BTreeSet<String>,
}

fn listed_by_cli(args: &[&str]) -> BTreeMap<String, Listed> {
    let out = run("zpool", &[&["import"], args].concat());
    let mut pools: BTreeMap<String, Listed> = BTreeMap::new();
    let (mut pool, mut section) = (String::new(), String::new());
    for line in out.lines() {
        if let Some((key, value)) = line.split_once(':').filter(|_| !line.starts_with('\t')) {
            key.trim().clone_into(&mut section);
            if section == "pool" {
                value.trim().clone_into(&mut pool);
                pools.insert(pool.clone(), Listed::default());
                continue;
            }
            let listed = pools.get_mut(&pool).unwrap();
            let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
            match section.as_str() {
                "id" => listed.id = value,
                "state" => listed.state = value,
                "status" => listed.status = value,
                "action" => listed.action = value,
                "see" => listed.see = value,
                "comment" => listed.comment = value,
                "config" => {}
                other => panic!("{other}: {line}"),
            }
            continue;
        }
        let Some(listed) = pools.get_mut(&pool) else { continue };
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }
        let more = format!(" {}", words.join(" "));
        match section.as_str() {
            "status" => listed.status.push_str(&more),
            "action" => listed.action.push_str(&more),
            "comment" => listed.action.push_str(&more),
            "config" if words.len() > 1 || words[0].starts_with('/') => {
                listed.config.insert(words[..words.len().min(2)].join(" "));
            }
            "config" => {}
            other => panic!("{other}: {line}"),
        }
    }
    pools
}

fn shown_state(vdev: &Vdev) -> &'static str {
    let stats = vdev.stats.as_ref().unwrap();
    match (stats.state, stats.aux) {
        (VdevState::Healthy, _) => "ONLINE",
        (VdevState::Degraded, _) => "DEGRADED",
        (VdevState::Faulted, _) | (VdevState::CantOpen, VdevAux::CorruptData | VdevAux::BadLog) => "FAULTED",
        (VdevState::Offline | VdevState::Closed, _) => "OFFLINE",
        (VdevState::Removed, _) => "REMOVED",
        (VdevState::CantOpen, _) => "UNAVAIL",
        other => panic!("{other:?}"),
    }
}

fn listed(pool: &ImportablePool) -> Listed {
    let config = pool.config();
    let explained = pool.status_explanation();
    let destroyed = if config.state == PoolState::Destroyed {
        " (DESTROYED)"
    } else {
        ""
    };
    let name = |vdev: &Vdev| vdev.name(&VdevNameArgs::default());
    let vdevs = config.vdev_tree.iter().skip(1);
    let vdevs = vdevs
        .filter(|vdev| !["hole", "missing"].contains(&vdev.vdev_type.as_str()))
        .map(|vdev| format!("{} {}", name(vdev), shown_state(vdev)));
    let aux = config.spares.iter().chain(&config.l2cache).map(name);
    let root = format!("{} {}", pool.name(), pool.health());
    Listed {
        id: pool.guid().to_string(),
        state: format!("{}{destroyed}", pool.health()),
        status: explained.as_ref().map(|told| told.reason.clone()).unwrap_or_default(),
        action: explained
            .as_ref()
            .map_or(
                Some("The pool can be imported using its name or numeric identifier.".to_owned()),
                |told| told.action.clone(),
            )
            .unwrap_or_default(),
        see: explained.and_then(|told| told.url).unwrap_or_default(),
        comment: config.comment.clone().unwrap_or_default(),
        config: std::iter::once(root).chain(vdevs).chain(aux).collect(),
    }
}

struct Case {
    name: &'static str,
    files: usize,
    opts: &'static [&'static str],
    vdevs: &'static str,
    commands: &'static [&'static str],
}

const MIRROR: Case = Case {
    name: "mirror",
    files: 2,
    opts: &[],
    vdevs: "mirror 0 1",
    commands: &["zpool export POOL"],
};

const CASES: [Case; 11] = [
    Case {
        name: "classes",
        files: 6,
        opts: &["-o", "comment=a pool"],
        vdevs: "mirror 0 1 log 2 cache 3 spare 4 special 5",
        ..MIRROR
    },
    Case {
        name: "leg",
        commands: &["zpool export POOL", "rm 1"],
        ..MIRROR
    },
    Case {
        name: "nolog",
        vdevs: "0 log 1",
        commands: &["zpool export POOL", "rm 1"],
        ..MIRROR
    },
    Case {
        name: "half",
        vdevs: "0 1",
        commands: &["zpool export POOL", "rm 1"],
        ..MIRROR
    },
    Case {
        name: "old",
        opts: &["-o", "version=28"],
        ..MIRROR
    },
    Case {
        name: "bare",
        opts: &["-d"],
        ..MIRROR
    },
    Case {
        name: "moved",
        files: 3,
        commands: &["zpool export POOL", "mv 0 2"],
        ..MIRROR
    },
    Case {
        name: "hole",
        files: 3,
        vdevs: "0 log 1",
        commands: &["zpool add -f POOL 2", "zpool remove POOL 1", "zpool export POOL"],
        ..MIRROR
    },
    Case {
        name: "offline",
        commands: &["zpool offline POOL 1", "zpool export POOL"],
        ..MIRROR
    },
    Case {
        name: "unlabelled",
        commands: &["zpool export POOL", "zpool labelclear -f 1"],
        ..MIRROR
    },
    Case {
        name: "destroyed",
        commands: &["zpool destroy POOL"],
        ..MIRROR
    },
];

#[test]
fn a_search_finds_the_pools_and_says_of_each_what_zpool_import_prints() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let mut dirs = Vec::new();
    let mut guards = Vec::new();
    for case in &CASES {
        let (pool, files) = ScratchPool::files(&live, &format!("search-{}", case.name), case.files, "128M");
        guards.push(CliPool::of_files(&live, &pool, case.opts, case.vdevs, &files));
        for command in case.commands {
            let command = with_files(&command.replace("POOL", &pool), &files);
            let command: Vec<&str> = command.iter().map(String::as_str).collect();
            run(command[0], &command[1..]);
        }
        dirs.push(dir_of(&files));
    }
    let paths: Vec<&Path> = dirs.iter().map(PathBuf::as_path).collect();
    let places: Vec<&str> = dirs.iter().flat_map(|dir| ["-d", dir.to_str().unwrap()]).collect();
    let cli = listed_by_cli(&places);
    let destroyed = listed_by_cli(&[&["-D"], &places[..]].concat());
    assert_eq!((cli.len(), destroyed.len()), (10, 1));
    let mut args = ImportablePoolsArgs {
        source: ImportSource::Paths(&paths),
        ..ImportablePoolsArgs::default()
    };
    let ours = |args: &ImportablePoolsArgs<'_>| -> BTreeMap<String, Listed> {
        let found = search(&live.zfs, args);
        found
            .iter()
            .map(|pool| (pool.name().to_owned(), listed(pool)))
            .collect()
    };
    let found = ours(&args);
    for (name, listed) in &cli {
        assert_eq!(found.get(name), Some(listed), "{name}");
    }
    assert_eq!(found.len(), cli.len());
    args.destroyed = true;
    let found = ours(&args);
    assert_eq!(found.len(), 11);
    for (name, listed) in &destroyed {
        assert_eq!(found.get(name), Some(listed), "{name}");
    }
    let name = format!("{}-search-half", live.pool);
    for pool in [PoolId::Name(&name), PoolId::Guid(cli[&name].id.parse().unwrap())] {
        let wanted = ImportablePoolsArgs {
            pool: Some(pool),
            ..args
        };
        assert_eq!(
            ours(&wanted).into_keys().collect::<Vec<_>>(),
            [name.as_str()],
            "{pool:?}"
        );
    }
    let imported = Path::new("/var/tmp").join(&live.pool);
    let args = ImportablePoolsArgs {
        source: ImportSource::Paths(&[&imported, Path::new("/var/tmp/no-such-path")]),
        ..ImportablePoolsArgs::default()
    };
    assert_eq!(search(&live.zfs, &args), []);
}

#[test]
fn a_pool_imported_here_is_the_one_that_zpool_import_makes_of_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (guard, files) = CliPool::exported(&live, "options", &["-d"], "mirror 0 1 log 2", 3);
    let pool = guard.0.as_str();
    let dir = dir_of(&files);
    let renamed = format!("{pool}-renamed");
    let root = format!("/var/tmp/{}/root", live.pool);
    let cache = format!("/var/tmp/{}/options.cache", live.pool);
    let altroot = format!("altroot={root}");
    let cachefile = format!("cachefile={cache}");
    type Ours<'a> = Box<dyn Fn(&mut ImportPoolArgs<'_>) + 'a>;
    let cases: Vec<(&str, Vec<&str>, Option<&str>, Ours<'_>)> = vec![
        ("plain", vec![], None, Box::new(|_| {})),
        (
            "altroot",
            vec!["-o", &altroot],
            None,
            Box::new(|args| {
                args.set("altroot", root.as_str()).unwrap();
            }),
        ),
        (
            "cachefile",
            vec!["-o", &altroot, "-o", &cachefile],
            None,
            Box::new(|args| {
                args.set("altroot", root.as_str()).unwrap();
                args.set("cachefile", cache.as_str()).unwrap();
            }),
        ),
        (
            "readonly",
            vec!["-o", "readonly=on", "-o", &altroot],
            None,
            Box::new(|args| {
                args.set("readonly", true).unwrap();
                args.set("altroot", root.as_str()).unwrap();
            }),
        ),
        (
            "temporary",
            vec!["-t"],
            Some(&renamed),
            Box::new(|args| {
                args.set("cachefile", "none").unwrap();
            }),
        ),
        (
            "properties",
            vec![
                "-o",
                "comment=set at import",
                "-o",
                "autotrim=on",
                "-o",
                "ashift=12",
                "-o",
                "feature@zstd_compress=enabled",
            ],
            None,
            Box::new(|args| {
                args.set("comment", "set at import").unwrap();
                args.set("autotrim", true).unwrap();
                args.set("ashift", 12).unwrap();
                args.set("user:note", "kept").unwrap();
                args.enable_feature("zstd_compress").unwrap();
            }),
        ),
    ];
    let mut twins = Vec::new();
    for by_cli in [true, false] {
        let copies = files.iter().map(|file| format!("{file}-copy"));
        for (file, copy) in files.iter().zip(copies) {
            let (from, to) = if by_cli { (file, &copy) } else { (&copy, file) };
            run("cp", &["--sparse=always", from, to]);
        }
        if !by_cli {
            files.iter().for_each(|file| {
                run("rm", &[&format!("{file}-copy")]);
            });
        }
        let mut side = Vec::new();
        for (case, cli, new_name, ours) in &cases {
            let name = new_name.unwrap_or(pool);
            if by_cli {
                let mut words = vec!["import", "-N", "-d", &files[0], "-d", &files[1], "-d", &files[2]];
                words.extend(cli);
                words.push(pool);
                words.extend(new_name);
                run("zpool", &words);
                if *case == "properties" {
                    run("zpool", &["set", "user:note=kept", pool]);
                }
            } else {
                let found = in_dir(&live.zfs, &dir);
                let mut args = ImportPoolArgs::new(&found);
                if let Some(name) = new_name {
                    args.name = ImportName::Temporary(name);
                }
                ours(&mut args);
                live.zfs.import_pool(&args).unwrap();
            }
            let mountpoint = live.zfs.resource(&ResourceArgs {
                name,
                props: ZfsPropSet::of(&[ZfsProp::Mountpoint]),
                altroot: Altroot::Cached,
                ..ResourceArgs::default()
            });
            let mountpoint = mountpoint.unwrap_or_else(|e| panic!("{case} {name} {by_cli}: {e:?}"));
            let mountpoint = mountpoint.props().string(ZfsProp::Mountpoint).unwrap().to_owned();
            let mounts = zfs_mounts(name, StatmountMask::MNT_POINT).len();
            side.push((*case, settings(name, "-"), vdev_tree(name, "-"), mountpoint, mounts));
            if by_cli {
                run("zpool", &["export", name]);
            } else {
                let lines = logged(name);
                let line = format!("zpool import {pool}");
                let count = lines.iter().filter(|logged| **logged == line).count();
                let writable = cases
                    .iter()
                    .take_while(|(name, ..)| name != case)
                    .filter(|(name, ..)| *name != "readonly");
                assert_eq!(
                    count,
                    writable.count() + usize::from(*case != "readonly"),
                    "{case}: {lines:?}"
                );
                live.zfs
                    .export_pool(&ExportPoolArgs {
                        name,
                        ..ExportPoolArgs::default()
                    })
                    .unwrap();
            }
            let label = read_vdev_label(File::open(&files[0]).unwrap()).unwrap().unwrap();
            assert_eq!(label.pool.as_deref(), Some(pool), "{case}");
        }
        twins.push(side);
    }
    for (ours, cli) in twins[1].iter().zip(&twins[0]) {
        assert_eq!(ours, cli);
    }
    assert_eq!(twins[0][0].3, format!("/{pool}"));
    assert_eq!(twins[0][1].3, format!("{root}/{pool}"));
    let found = in_dir(&live.zfs, &dir);
    let mut args = ImportPoolArgs::new(&found);
    args.name = ImportName::New(&renamed);
    live.zfs.import_pool(&args).unwrap();
    assert!(pool_names().contains(&renamed));
    live.zfs
        .export_pool(&ExportPoolArgs {
            name: &renamed,
            force: true,
            ..ExportPoolArgs::default()
        })
        .unwrap();
    assert_eq!(in_dir(&live.zfs, &dir).name(), renamed);
    let _ = std::fs::remove_file(&cache);
}

#[test]
fn an_import_the_kernel_refuses_says_why_and_changes_nothing() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (guard, files) = CliPool::exported(&live, "refused", &[], "0 log mirror 1 2", 3);
    let pool = guard.0.as_str();
    let dir = dir_of(&files);
    let reason = |args: &ImportPoolArgs<'_>| match live.zfs.import_pool(args) {
        Err(Error::Import { pool: name, reason }) => {
            assert_eq!(name, pool);
            assert!(!pool_names().iter().any(|name| name == pool));
            reason
        }
        other => panic!("{other:?}"),
    };
    let found = in_dir(&live.zfs, &dir);
    let mut args = ImportPoolArgs::new(&found);
    args.name = ImportName::New(&live.pool);
    assert_eq!(reason(&args), ImportError::Exists);

    for file in &files[1..] {
        run("rm", &[file]);
    }
    let args = ImportPoolArgs::new(&found);
    let ImportError::MissingLog(vdevs) = reason(&args) else {
        panic!()
    };
    let missing: Vec<_> = vdevs
        .iter()
        .flat_map(Vdev::iter)
        .filter_map(|vdev| vdev.path.clone())
        .collect();
    assert_eq!(missing, [PathBuf::from(&files[1]), PathBuf::from(&files[2])]);
    refused_by("zpool", &["import", "-d", dir.to_str().unwrap(), pool]);

    let found = in_dir(&live.zfs, &dir);
    let mut args = ImportPoolArgs::new(&found);
    args.allow_missing_log = true;
    live.zfs.import_pool(&args).unwrap();
    let tree = vdev_tree(pool, "-");
    assert_eq!(
        tree.iter().filter(|line| line.ends_with(" UNAVAIL")).count(),
        3,
        "{tree:?}"
    );
    assert!(matches!(
        live.zfs.import_pool(&args),
        Err(Error::Import {
            reason: ImportError::Exists,
            ..
        })
    ));
}

#[test]
fn a_pool_that_another_host_has_imported_needs_force_as_zpool_import_needs_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let pool = format!("{}-foreign", live.pool);
    let _guard = ScratchPool(pool.clone());
    let (_, files) = ScratchPool::files(&live, "taken", 1, "128M");
    let original = format!("/var/tmp/{}/foreign/d0", live.pool);
    run("cp", &["--sparse=always", &original, &files[0]]);
    let dir = dir_of(&files);
    let found = in_dir(&live.zfs, &dir);
    run("cmp", &[&original, &files[0]]);
    let cli = listed_by_cli(&["-d", dir.to_str().unwrap()]);
    assert_eq!(cli.get(&pool), Some(&listed(&found)));
    let mut args = ImportPoolArgs::new(&found);
    args.set("cachefile", "none").unwrap();
    let Err(Error::Import {
        reason: ImportError::OtherHost {
            hostid,
            hostname,
            timestamp,
        },
        ..
    }) = live.zfs.import_pool(&args)
    else {
        panic!()
    };
    assert_eq!(
        (hostid, hostname.as_deref()),
        (0x1234_5678, found.config().hostname.as_deref())
    );
    assert!(timestamp.is_some_and(|written| written > 1_700_000_000));
    let refused = refused_by("zpool", &["import", "-d", dir.to_str().unwrap(), &pool]);
    assert!(refused.contains("hostid=12345678"), "{refused}");
    args.force = true;
    live.zfs.import_pool(&args).unwrap();
    assert!(pool_names().contains(&pool));
}

struct OtherHost {
    device: File,
    states: [Vec<u8>; 2],
}

impl OtherHost {
    const STARTS: [u64; 4] = [0, 256 << 10, (256 << 20) - (512 << 10), (256 << 20) - (256 << 10)];

    fn new(live: &Live, file: &str) -> Self {
        let [first, later] = ["d0", "later"].map(|name| format!("/var/tmp/{}/multihost/{name}", live.pool));
        run("cp", &["--sparse=always", &first, file]);
        let labels = |file: &str| {
            let file = File::open(file).unwrap();
            let mut labels = vec![0; 1 << 20];
            for (label, start) in labels.chunks_mut(256 << 10).zip(Self::STARTS) {
                file.read_exact_at(label, start).unwrap();
            }
            labels
        };
        Self {
            device: File::options().write(true).open(file).unwrap(),
            states: [labels(&first), labels(&later)],
        }
    }

    fn write(&self, state: usize) {
        for (label, start) in self.states[state].chunks(256 << 10).zip(Self::STARTS) {
            self.device.write_all_at(label, start).unwrap();
        }
    }

    fn while_it_writes<T>(&self, run: impl FnOnce() -> T) -> T {
        self.write(0);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                sleep(Duration::from_secs(2));
                self.write(1);
            });
            run()
        })
    }
}

#[test]
fn a_multihost_pool_is_imported_only_once_its_other_host_stops_writing_to_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let pool = format!("{}-multihost", live.pool);
    let _guard = ScratchPool(pool.clone());
    let (_, files) = ScratchPool::files(&live, "claimed", 1, "256M");
    let dir = dir_of(&files);
    let other = OtherHost::new(&live, &files[0]);
    let active = |error: Error| match error {
        Error::Import {
            reason: ImportError::ActiveOnHost { hostid, hostname },
            ..
        } => assert_eq!((hostid, hostname.is_some()), (0x1234_5678, true)),
        other => panic!("{other:?}"),
    };
    let found = other.while_it_writes(|| in_dir(&live.zfs, &dir));
    let cli = other.while_it_writes(|| listed_by_cli(&["-d", dir.to_str().unwrap()]));
    assert_eq!(cli.get(&pool), Some(&listed(&found)));
    let mut args = ImportPoolArgs::new(&found);
    args.set("cachefile", "none").unwrap();
    active(live.zfs.import_pool(&args).unwrap_err());
    args.force = true;
    active(other.while_it_writes(|| live.zfs.import_pool(&args).unwrap_err()));
    assert!(!pool_names().contains(&pool));

    let found = in_dir(&live.zfs, &dir);
    let mut args = ImportPoolArgs::new(&found);
    args.set("cachefile", "none").unwrap();
    assert!(matches!(
        live.zfs.import_pool(&args),
        Err(Error::Import {
            reason: ImportError::OtherHost { .. },
            ..
        })
    ));
    args.force = true;
    live.zfs.import_pool(&args).unwrap();
    assert!(pool_names().contains(&pool));
}

#[test]
fn a_cache_file_gives_the_pools_that_zpool_import_finds_in_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (pool, files) = ScratchPool::files(&live, "cached", 2, "128M");
    let cache = format!("/var/tmp/{}/cached.cache", live.pool);
    let kept = format!("{cache}-kept");
    let guard = CliPool::of_files(
        &live,
        &pool,
        &["-o", &format!("cachefile={cache}")],
        "mirror 0 1",
        &files,
    );
    run("cp", &[&cache, &kept]);
    let args = ImportablePoolsArgs {
        source: ImportSource::CacheFile(Path::new(&kept)),
        ..ImportablePoolsArgs::default()
    };
    assert_eq!(search(&live.zfs, &args), []);
    run("zpool", &["export", &pool]);
    let found = search(&live.zfs, &args);
    assert_eq!(found.len(), 1);
    let cli = listed_by_cli(&["-c", &kept]);
    assert_eq!(cli.get(&pool), Some(&listed(&found[0])));
    for (wanted, count) in [
        (PoolId::Name(&pool), 1),
        (PoolId::Guid(found[0].guid()), 1),
        (PoolId::Name("other"), 0),
        (PoolId::Guid(1), 0),
    ] {
        let args = ImportablePoolsArgs {
            pool: Some(wanted),
            ..args
        };
        assert_eq!(search(&live.zfs, &args).len(), count, "{wanted:?}");
    }
    live.zfs.import_pool(&ImportPoolArgs::new(&found[0])).unwrap();
    assert!(pool_names().contains(&pool));
    drop(guard);
    let _ = std::fs::remove_file(&kept);
}

#[test]
fn a_pool_exported_here_leaves_what_zpool_export_leaves() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let root = format!("/var/tmp/{}/root", live.pool);
    let mut left = Vec::new();
    for by_cli in [true, false] {
        let side = if by_cli { "cli-export" } else { "ours-export" };
        let (pool, files) = ScratchPool::files(&live, side, 1, "128M");
        let _guard = CliPool::of_files(&live, &pool, &[], "0", &files);
        for (child, point) in [("a", None), ("own", Some(format!("/{side}-own")))] {
            let name = format!("{pool}/{child}");
            let mut args = CreateResourceArgs::new(&name, NewResource::Filesystem);
            args.mount = true;
            if let Some(point) = point {
                args.set("mountpoint", point).unwrap();
            }
            live.zfs.create_resource(&args).unwrap();
        }
        assert_eq!(zfs_mounts(&pool, StatmountMask::MNT_POINT).len(), 3);
        let busy = File::open(format!("{root}/{pool}/a")).unwrap();
        if by_cli {
            refused_by("zpool", &["export", &pool]);
        } else {
            let mut export = ExportPoolArgs {
                name: &pool,
                force: true,
                ..ExportPoolArgs::default()
            };
            match live.zfs.export_pool(&export) {
                Err(Error::PoolRefused {
                    reason: PoolRefusal::Mounted(points),
                    ..
                }) => assert_eq!(points.len(), 3, "{points:?}"),
                other => panic!("{other:?}"),
            }
            assert_eq!(zfs_mounts(&pool, StatmountMask::MNT_POINT).len(), 3);
            export.unmount = true;
            match live.zfs.export_pool(&export) {
                Err(e @ Error::Unmount { .. }) => assert_eq!(e.errno(), Some(Errno::EBUSY)),
                other => panic!("{other:?}"),
            }
        }
        assert!(pool_names().contains(&pool));
        drop(busy);
        if by_cli {
            run("zpool", &["export", &pool]);
        } else {
            live.zfs
                .export_pool(&ExportPoolArgs {
                    name: &pool,
                    unmount: true,
                    force: false,
                })
                .unwrap();
        }
        assert!(!pool_names().contains(&pool));
        assert_eq!(zfs_mounts(&pool, StatmountMask::MNT_POINT).len(), 0);
        let label = read_vdev_label(File::open(&files[0]).unwrap()).unwrap().unwrap();
        assert_eq!(label.state, PoolState::Exported);
        let dirs = [
            format!("{root}/{pool}"),
            format!("{root}/{pool}/a"),
            format!("{root}/{side}-own"),
        ];
        left.push(dirs.map(|dir| Path::new(&dir).exists()));
        let _ = std::fs::remove_dir(format!("{root}/{side}-own"));
        if !by_cli {
            let dir = dir_of(&files);
            let found = in_dir(&live.zfs, &dir);
            live.zfs.import_pool(&ImportPoolArgs::new(&found)).unwrap();
            assert!(
                logged(&pool).contains(&"zpool export".to_owned()),
                "{:?}",
                logged(&pool)
            );
            let export = ExportPoolArgs {
                name: &pool,
                force: true,
                ..ExportPoolArgs::default()
            };
            live.zfs.export_pool(&export).unwrap();
            match live.zfs.export_pool(&export) {
                Err(Error::NoSuchPool(name)) => assert_eq!(name, pool),
                other => panic!("{other:?}"),
            }
        }
    }
    assert_eq!(left[0], left[1]);
}

#[test]
fn a_pool_that_uses_a_shared_spare_is_exported_only_with_force() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (pool, files) = ScratchPool::files(&live, "sharing", 3, "128M");
    let (other, other_files) = ScratchPool::files(&live, "shared", 1, "128M");
    let _guard = CliPool::of_files(&live, &pool, &[], "mirror 0 1 spare 2", &files);
    let _other = CliPool::create(&live, &other, &[], &[&other_files[0], "spare", &files[2]]);
    run("zpool", &["replace", "-w", &pool, &files[1], &files[2]]);
    let mut args = ExportPoolArgs {
        name: &pool,
        unmount: true,
        force: false,
    };
    match live.zfs.export_pool(&args) {
        Err(e @ Error::Ioctl(_)) => assert_eq!(e.errno(), Some(Errno::EXDEV)),
        other => panic!("{other:?}"),
    }
    refused_by("zpool", &["export", &pool]);
    args.force = true;
    live.zfs.export_pool(&args).unwrap();
    assert!(!pool_names().contains(&pool));
}

#[test]
fn a_user_cannot_search_devices_or_import_or_export_a_pool() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let denied = live.zfs.importable_pools(&ImportablePoolsArgs::default());
    match denied.map(Iterator::count) {
        Err(e @ Error::PoolSearch { .. }) => assert_eq!(e.errno(), Some(Errno::EACCES)),
        other => panic!("{other:?}"),
    }
    let dir = Path::new("/var/tmp").join(&live.pool).join("foreign");
    let args = ImportablePoolsArgs {
        source: ImportSource::Paths(&[&dir]),
        ..ImportablePoolsArgs::default()
    };
    let found: Vec<_> = live.zfs.importable_pools(&args).unwrap().collect();
    match &found[..] {
        [Err(e @ Error::Import { pool, .. })] => {
            assert_eq!(
                (pool, e.errno()),
                (&format!("{}-foreign", live.pool), Some(Errno::EPERM))
            );
        }
        other => panic!("{other:?}"),
    }
    let export = ExportPoolArgs {
        name: &live.pool,
        unmount: true,
        force: false,
    };
    assert_eq!(live.zfs.export_pool(&export).unwrap_err().errno(), Some(Errno::EPERM));
    let args = PoolArgs {
        name: &live.pool,
        want: PoolMask::CONFIG,
        ..PoolArgs::default()
    };
    assert!(live.zfs.pool(&args).is_ok());
}
