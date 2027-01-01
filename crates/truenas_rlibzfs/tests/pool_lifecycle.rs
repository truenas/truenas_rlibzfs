// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::path::Path;
use std::process::Command;

use common::{
    CliPool, Live, ScratchPool, as_root, as_user, live, logged, pool_names, run, settings, vdev_tree, zfs_mounts,
};
use truenas_rlibzfs::{
    CreatePoolArgs, CreateResourceArgs, CreateSnapshotsArgs, DestroyPoolArgs, Device, Errno, Error, KeyFormat,
    MountResourceArgs, NewEncryption, NewKeySource, NewResource, NewSnapshots, Parity, PoolRefusal, PoolVdevs,
    UnmountResourceArgs, VdevSpec,
};
use truenas_ros::mount::StatmountMask;

const EOVERFLOW: i32 = 75;

fn mounts(pool: &str) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = zfs_mounts(pool, StatmountMask::MNT_POINT)
        .into_iter()
        .map(|mount| (mount.sb_source.unwrap(), mount.mnt_point.unwrap().display().to_string()))
        .collect();
    found.sort();
    found
}

fn pool_exists(pool: &str) -> bool {
    pool_names().iter().any(|name| name == pool)
}

struct Layout {
    name: &'static str,
    cli: fn(&[String]) -> Vec<String>,
    ours: fn(&[String]) -> PoolVdevs<'_>,
    files: usize,
}

fn file(path: &str) -> Device<'_> {
    Device::File(path)
}

const LAYOUTS: [Layout; 4] = [
    Layout {
        name: "classes",
        cli: |d| {
            let words = [
                "mirror", "0", "1", "log", "mirror", "2", "3", "special", "mirror", "4", "5", "dedup", "6",
            ];
            let words = words.into_iter().chain(["cache", "7", "spare", "8"]);
            words
                .map(|word| match word.parse::<usize>() {
                    Ok(at) => d[at].clone(),
                    Err(_) => word.to_owned(),
                })
                .collect()
        },
        ours: |d| PoolVdevs {
            storage: vec![VdevSpec::Mirror(vec![file(&d[0]), file(&d[1])])],
            log: vec![VdevSpec::Mirror(vec![file(&d[2]), file(&d[3])])],
            special: vec![VdevSpec::Mirror(vec![file(&d[4]), file(&d[5])])],
            dedup: vec![VdevSpec::Device(file(&d[6]))],
            cache: vec![file(&d[7])],
            spares: vec![file(&d[8])],
        },
        files: 9,
    },
    Layout {
        name: "raidz",
        cli: |d| {
            ["raidz2"]
                .into_iter()
                .map(str::to_owned)
                .chain(d.iter().cloned())
                .collect()
        },
        ours: |d| PoolVdevs {
            storage: vec![VdevSpec::RaidZ {
                parity: Parity::Double,
                devices: d.iter().map(|path| file(path)).collect(),
            }],
            ..PoolVdevs::default()
        },
        files: 4,
    },
    Layout {
        name: "draid",
        cli: |d| {
            ["draid1:2d:1s"]
                .into_iter()
                .map(str::to_owned)
                .chain(d.iter().cloned())
                .collect()
        },
        ours: |d| PoolVdevs {
            storage: vec![VdevSpec::DRaid {
                parity: Parity::Single,
                data: Some(2),
                spares: 1,
                devices: d.iter().map(|path| file(path)).collect(),
            }],
            ..PoolVdevs::default()
        },
        files: 5,
    },
    Layout {
        name: "stripe",
        cli: |d| d.to_vec(),
        ours: |d| PoolVdevs {
            storage: d.iter().map(|path| VdevSpec::Device(file(path))).collect(),
            ..PoolVdevs::default()
        },
        files: 2,
    },
];

#[test]
fn a_pool_created_here_has_the_vdevs_features_properties_and_key_of_its_twin_from_zpool_create() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    for layout in &LAYOUTS {
        let cli_side = format!("cli-{}", layout.name);
        let our_side = format!("ours-{}", layout.name);
        let (cli_name, cli_files) = ScratchPool::files(&live, &cli_side, layout.files, "256M");
        let (our_name, our_files) = ScratchPool::files(&live, &our_side, layout.files, "256M");
        let cli_vdevs = (layout.cli)(&cli_files);
        let cli_vdevs: Vec<&str> = cli_vdevs.iter().map(String::as_str).collect();
        let opts = [
            "-o",
            "ashift=12",
            "-o",
            "comment=twin",
            "-O",
            "compression=lz4",
            "-O",
            "atime=off",
        ];
        let cli = CliPool::create(&live, &cli_name, &opts, &cli_vdevs);
        let mut args = CreatePoolArgs::new(&our_name, (layout.ours)(&our_files));
        args.force = true;
        args.mount = true;
        args.set("ashift", 12)
            .unwrap()
            .set("comment", "twin")
            .unwrap()
            .set_root_dataset("compression", "lz4")
            .unwrap()
            .set_root_dataset("atime", "off")
            .unwrap();
        let ours = ScratchPool::create(&live, &mut args);
        assert_eq!(
            vdev_tree(&ours.0, &our_side),
            vdev_tree(&cli.0, &cli_side),
            "{}",
            layout.name
        );
        assert_eq!(
            settings(&ours.0, &our_side),
            settings(&cli.0, &cli_side),
            "{}",
            layout.name
        );
        let logged = logged(&ours.0);
        assert!(logged.contains(&format!("zpool create {}", ours.0)), "{logged:?}");
    }
    let key = format!("/var/tmp/{}/pool-key", live.pool);
    std::fs::write(&key, "a passphrase for both twins\n").unwrap();
    let location = format!("file://{key}");
    let (cli_name, cli_files) = ScratchPool::files(&live, "cli-crypt", 1, "128M");
    let (our_name, our_files) = ScratchPool::files(&live, "ours-crypt", 1, "128M");
    let opts = [
        "-O",
        "encryption=on",
        "-O",
        "keyformat=passphrase",
        "-O",
        &format!("keylocation={location}"),
        "-O",
        "pbkdf2iters=1300000",
    ];
    let cli = CliPool::create(&live, &cli_name, &opts, &[&cli_files[0]]);
    let mut args = CreatePoolArgs::new(
        &our_name,
        PoolVdevs {
            storage: vec![VdevSpec::Device(file(&our_files[0]))],
            ..PoolVdevs::default()
        },
    );
    args.mount = true;
    args.encryption = Some(NewEncryption::new(
        KeyFormat::Passphrase,
        NewKeySource::Location(&location),
    ));
    let ours = ScratchPool::create(&live, &mut args);
    let shown = |pool: &str, side: &str| {
        run(
            "zfs",
            &[
                "get",
                "-Hp",
                "-o",
                "property,value,source",
                "encryption,keyformat,keylocation,pbkdf2iters,encryptionroot,keystatus,mounted",
                pool,
            ],
        )
        .replace(side, "side")
    };
    assert_eq!(shown(&ours.0, "ours-crypt"), shown(&cli.0, "cli-crypt"));
    for pool in [&ours.0, &cli.0] {
        run("zfs", &["unmount", pool]);
        run("zfs", &["unload-key", pool]);
        run("zfs", &["load-key", pool]);
        assert_eq!(
            run("zfs", &["get", "-H", "-o", "value", "keystatus", pool]).trim(),
            "available"
        );
    }
    drop((ours, cli));
    let _ = std::fs::remove_file(&key);
}

fn populate(live: &Live, pool: &str, side: &str, by_cli: bool) {
    let child = format!("{pool}/a");
    let own = format!("{pool}/own");
    let point = format!("mountpoint=/{side}-own");
    let snapshot = format!("{child}@s");
    if by_cli {
        run("zfs", &["create", &child]);
        run("zfs", &["create", "-o", &point, &own]);
        run("zfs", &["snapshot", &snapshot]);
    } else {
        for (name, props) in [(&child, None), (&own, Some(format!("/{side}-own")))] {
            let mut args = CreateResourceArgs::new(name, NewResource::Filesystem);
            args.mount = true;
            if let Some(point) = props {
                args.set("mountpoint", point).unwrap();
            }
            live.zfs.create_resource(&args).unwrap();
        }
        live.zfs
            .create_snapshots(&CreateSnapshotsArgs {
                snapshots: NewSnapshots::Named(&[snapshot.as_str()]),
                user_props: &[],
            })
            .unwrap();
    }
    let root = format!("/var/tmp/{}/root", live.pool);
    std::fs::read_dir(format!("{root}/{pool}/a/.zfs/snapshot/s"))
        .unwrap()
        .for_each(drop);
}

#[test]
fn a_pool_destroyed_here_leaves_no_mount_and_the_directories_its_twin_leaves_after_zpool_destroy() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let root = format!("/var/tmp/{}/root", live.pool);
    let mut left = Vec::new();
    for side in ["cli-gone", "ours-gone"] {
        let (pool, files) = ScratchPool::files(&live, side, 1, "128M");
        let by_cli = side.starts_with("cli");
        let _cli;
        let _ours;
        if by_cli {
            _cli = CliPool::create(&live, &pool, &[], &[&files[0]]);
        } else {
            let mut args = CreatePoolArgs::new(
                &pool,
                PoolVdevs {
                    storage: vec![VdevSpec::Device(file(&files[0]))],
                    ..PoolVdevs::default()
                },
            );
            args.mount = true;
            _ours = ScratchPool::create(&live, &mut args);
        }
        let hidden = format!("{root}/{pool}/a");
        if by_cli {
            run("zfs", &["unmount", &pool]);
            std::fs::create_dir(&hidden).unwrap();
            run("zfs", &["mount", &pool]);
        } else {
            live.zfs
                .unmount_resource(&UnmountResourceArgs {
                    resource: &pool,
                    ..UnmountResourceArgs::default()
                })
                .unwrap();
            std::fs::create_dir(&hidden).unwrap();
            live.zfs
                .mount_resource(&MountResourceArgs {
                    resource: &pool,
                    ..MountResourceArgs::default()
                })
                .unwrap();
        }
        populate(&live, &pool, side, by_cli);
        assert_eq!(mounts(&pool).len(), 4, "{side}");
        if by_cli {
            run("zpool", &["destroy", &pool]);
        } else {
            let refused = live.zfs.destroy_pool(&DestroyPoolArgs {
                name: &pool,
                unmount: false,
            });
            let Err(Error::PoolRefused {
                reason: PoolRefusal::Mounted(points),
                ..
            }) = &refused
            else {
                panic!("{refused:?}")
            };
            assert_eq!(points.len(), 3, "{points:?}");
            assert_eq!(mounts(&pool).len(), 4);
            live.zfs
                .destroy_pool(&DestroyPoolArgs {
                    name: &pool,
                    unmount: true,
                })
                .unwrap();
        }
        assert!(!pool_exists(&pool), "{side}");
        assert_eq!(mounts(&pool), [], "{side}");
        let dirs = [
            format!("{root}/{pool}"),
            format!("{root}/{pool}/a"),
            format!("{root}/{side}-own"),
        ];
        left.push(dirs.map(|dir| Path::new(&dir).exists()));
        let _ = std::fs::remove_dir(format!("{root}/{side}-own"));
    }
    assert_eq!(left[0], [false, false, true]);
    assert_eq!(left[1], left[0]);
}

#[test]
fn a_busy_mount_leaves_the_pool_here_undestroyed_with_the_mounts_zpool_destroy_leaves_of_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let root = format!("/var/tmp/{}/root", live.pool);
    let mut left = Vec::new();
    for side in ["cli-busy", "ours-busy"] {
        let (pool, files) = ScratchPool::files(&live, side, 1, "128M");
        let by_cli = side.starts_with("cli");
        let _cli;
        let ours;
        if by_cli {
            _cli = CliPool::create(&live, &pool, &[], &[&files[0]]);
            ours = None;
        } else {
            let mut args = CreatePoolArgs::new(
                &pool,
                PoolVdevs {
                    storage: vec![VdevSpec::Device(file(&files[0]))],
                    ..PoolVdevs::default()
                },
            );
            args.mount = true;
            ours = Some(ScratchPool::create(&live, &mut args));
        }
        populate(&live, &pool, side, by_cli);
        let open = std::fs::File::open(format!("{root}/{pool}")).unwrap();
        if by_cli {
            let out = Command::new("zpool").args(["destroy", &pool]).output().unwrap();
            assert!(!out.status.success());
        } else {
            match live.zfs.destroy_pool(&DestroyPoolArgs {
                name: &pool,
                unmount: true,
            }) {
                Err(e @ Error::Unmount { .. }) => assert_eq!(e.errno(), Some(Errno::EBUSY)),
                other => panic!("{other:?}"),
            }
        }
        assert!(pool_exists(&pool), "{side}");
        let shown: Vec<(String, String)> = mounts(&pool)
            .into_iter()
            .map(|(source, point)| (source.replace(side, "side"), point.replace(side, "side")))
            .collect();
        left.push(shown);
        drop(open);
        drop(ours);
        let _ = Command::new("zpool").args(["destroy", "-f", &pool]).output();
        assert!(!pool_exists(&pool), "{side}");
        let _ = std::fs::remove_dir(format!("{root}/{side}-own"));
    }
    assert!(!left[0].is_empty());
    assert_eq!(left[1], left[0]);
}

#[test]
fn a_snapshot_of_the_root_mounted_outside_it_is_unmounted_here_where_it_leaves_zpool_destroy_busy() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let root = format!("/var/tmp/{}/root", live.pool);
    for side in ["cli-rootsnap", "ours-rootsnap"] {
        let (pool, files) = ScratchPool::files(&live, side, 1, "128M");
        let by_cli = side.starts_with("cli");
        let mut args = CreatePoolArgs::new(
            &pool,
            PoolVdevs {
                storage: vec![VdevSpec::Device(file(&files[0]))],
                ..PoolVdevs::default()
            },
        );
        args.mount = true;
        let scratch = ScratchPool::create(&live, &mut args);
        let snapshot = format!("{pool}@r");
        live.zfs
            .create_snapshots(&CreateSnapshotsArgs {
                snapshots: NewSnapshots::Named(&[snapshot.as_str()]),
                user_props: &[],
            })
            .unwrap();
        let point = format!("{root}/{side}-snap");
        live.zfs
            .mount_resource(&MountResourceArgs {
                resource: &snapshot,
                mount_point: Some(&point),
                ..MountResourceArgs::default()
            })
            .unwrap();
        assert_eq!(mounts(&pool).len(), 2, "{side}");
        if by_cli {
            let out = Command::new("zpool").args(["destroy", &pool]).output().unwrap();
            assert!(!out.status.success());
            assert!(pool_exists(&pool));
            assert_eq!(mounts(&pool), [(snapshot.clone(), point.clone())]);
            live.zfs
                .unmount_resource(&UnmountResourceArgs {
                    resource: &snapshot,
                    ..UnmountResourceArgs::default()
                })
                .unwrap();
        } else {
            live.zfs
                .destroy_pool(&DestroyPoolArgs {
                    name: &pool,
                    unmount: true,
                })
                .unwrap();
            assert!(!pool_exists(&pool));
            assert_eq!(mounts(&pool), []);
        }
        drop(scratch);
        let _ = std::fs::remove_dir(&point);
    }
}

#[test]
fn a_pool_whose_device_the_kernel_refuses_is_not_created_here_as_zpool_create_creates_no_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (cli_name, cli_files) = ScratchPool::files(&live, "cli-small", 1, "32M");
    let (our_name, our_files) = ScratchPool::files(&live, "ours-small", 1, "32M");
    let root = format!("/var/tmp/{}/root", live.pool);
    let out = Command::new("zpool")
        .args(["create", "-R", &root, &cli_name, &cli_files[0]])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let mut args = CreatePoolArgs::new(
        &our_name,
        PoolVdevs {
            storage: vec![VdevSpec::Device(file(&our_files[0]))],
            ..PoolVdevs::default()
        },
    );
    args.set("altroot", root.as_str())
        .unwrap()
        .set("cachefile", "none")
        .unwrap();
    assert_eq!(live.zfs.create_pool(&args).unwrap_err().errno(), Some(Errno(EOVERFLOW)));
    assert!(!pool_exists(&cli_name));
    assert!(!pool_exists(&our_name));
}

#[test]
fn a_user_is_refused_a_pool_create_by_the_kernel_and_a_pool_destroy_at_its_first_unmount() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let file = format!("/var/tmp/rlibzfs-user-{}", std::process::id());
    run("truncate", &["-s", "128M", &file]);
    let name = format!("{}-user", live.pool);
    let args = CreatePoolArgs::new(
        &name,
        PoolVdevs {
            storage: vec![VdevSpec::Device(Device::File(&file))],
            ..PoolVdevs::default()
        },
    );
    assert_eq!(live.zfs.create_pool(&args).unwrap_err().errno(), Some(Errno::EPERM));
    assert!(!pool_exists(&name));
    let _ = std::fs::remove_file(&file);
    match live.zfs.destroy_pool(&DestroyPoolArgs {
        name: &live.pool,
        unmount: true,
    }) {
        Err(e @ Error::Unmount { .. }) => assert_eq!(e.errno(), Some(Errno::EPERM)),
        other => panic!("{other:?}"),
    }
    assert!(pool_exists(&live.pool));
}
