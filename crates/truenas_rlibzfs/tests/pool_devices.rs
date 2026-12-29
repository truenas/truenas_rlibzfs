// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::process::Command;

use common::{
    CliPool, Live, Loop, ScratchPool, as_root, as_user, fill, live, logged, mountpoint, run, settle, vdev_ashifts,
    vdev_tree,
};
use truenas_rlibzfs::{
    AddVdevsArgs, AttachVdevArgs, ClearPoolErrorsArgs, CreatePoolArgs, DedupPrune, Device, Errno, Error,
    MountResourceArgs, OfflineDeviceArgs, OnlineDeviceArgs, Parity, PoolRefusal, PoolScan, PoolTrim, PoolVdevs,
    PruneDedupTableArgs, ReplaceVdevArgs, ScanPoolArgs, TrimPoolArgs, UpgradePoolArgs, VdevSpec, VdevState,
    WaitActivity, WaitForActivityArgs,
};

const ENOANO: i32 = 55;

fn twins(
    live: &Live,
    name: &str,
    count: usize,
    cli: impl Fn(&[String]) -> Vec<String>,
    ours: impl for<'a> Fn(&'a [String]) -> PoolVdevs<'a>,
) -> (CliPool, Vec<String>, ScratchPool, Vec<String>) {
    let (cli_name, cli_files) = ScratchPool::files(live, &format!("cli-{name}"), count + 4, "256M");
    let (our_name, our_files) = ScratchPool::files(live, &format!("ours-{name}"), count + 4, "256M");
    let words = cli(&cli_files[..count]);
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let cli_pool = CliPool::create(live, &cli_name, &["-o", "ashift=13"], &words);
    let mut args = CreatePoolArgs::new(&our_name, ours(&our_files[..count]));
    args.force = true;
    args.set("ashift", 13).unwrap();
    let our_pool = ScratchPool::create(live, &mut args);
    (cli_pool, cli_files, our_pool, our_files)
}

fn lone(live: &Live, name: &str) -> (ScratchPool, Vec<String>) {
    let (pool, files) = ScratchPool::files(live, name, 5, "256M");
    let mut args = CreatePoolArgs::new(&pool, our_mirror(&files[..2]));
    args.force = true;
    (ScratchPool::create(live, &mut args), files)
}

fn mirror(files: &[String]) -> Vec<String> {
    std::iter::once("mirror".to_owned())
        .chain(files.iter().cloned())
        .collect()
}

fn our_mirror(files: &[String]) -> PoolVdevs<'_> {
    PoolVdevs {
        storage: vec![VdevSpec::Mirror(files.iter().map(|path| Device::File(path)).collect())],
        ..PoolVdevs::default()
    }
}

fn raidz1(files: &[String]) -> Vec<String> {
    std::iter::once("raidz1".to_owned())
        .chain(files.iter().cloned())
        .collect()
}

fn our_raidz1(files: &[String]) -> PoolVdevs<'_> {
    PoolVdevs {
        storage: vec![VdevSpec::RaidZ {
            parity: Parity::Single,
            devices: files.iter().map(|path| Device::File(path)).collect(),
        }],
        ..PoolVdevs::default()
    }
}

fn stripe(files: &[String]) -> Vec<String> {
    let mut words = files[..2].to_vec();
    words.extend([
        "cache".to_owned(),
        files[2].clone(),
        "spare".to_owned(),
        files[3].clone(),
    ]);
    words
}

fn our_stripe(files: &[String]) -> PoolVdevs<'_> {
    PoolVdevs {
        storage: files[..2]
            .iter()
            .map(|path| VdevSpec::Device(Device::File(path)))
            .collect(),
        cache: vec![Device::File(&files[2])],
        spares: vec![Device::File(&files[3])],
        ..PoolVdevs::default()
    }
}

fn side(pool: &str, live: &Live) -> String {
    pool.strip_prefix(&format!("{}-", live.pool)).unwrap().to_owned()
}

fn ashifts(pool: &str, side: &str) -> Vec<String> {
    vdev_ashifts(pool)
        .iter()
        .map(|line| line.replace(side, "side"))
        .collect()
}

fn layout(pool: &str, live: &Live) -> (Vec<String>, Vec<String>) {
    let side = side(pool, live);
    (vdev_tree(pool, &side), ashifts(pool, &side))
}

fn zpool(args: &[&str]) -> std::process::Output {
    Command::new("zpool").args(args).output().unwrap()
}

fn wait(live: &Live, pool: &str, activity: WaitActivity) {
    live.zfs
        .wait_for_activity(&WaitForActivityArgs { pool, activity })
        .unwrap();
}

#[test]
fn vdevs_added_here_leave_the_vdevs_and_sector_sizes_that_zpool_add_leaves() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (cli, cli_files, ours, our_files) = twins(&live, "add", 2, mirror, our_mirror);
    let f = &cli_files;
    run("zpool", &["add", &cli.0, "mirror", &f[2], &f[3], "cache", &f[4]]);
    let o = &our_files;
    let vdevs = PoolVdevs {
        storage: vec![VdevSpec::Mirror(vec![Device::File(&o[2]), Device::File(&o[3])])],
        cache: vec![Device::File(&o[4])],
        ..PoolVdevs::default()
    };
    let mut args = AddVdevsArgs {
        pool: &ours.0,
        vdevs,
        force: false,
        dry_run: true,
    };
    let before = layout(&ours.0, &live);
    live.zfs.add_vdevs(&args).unwrap();
    assert_eq!(layout(&ours.0, &live), before);
    args.dry_run = false;
    live.zfs.add_vdevs(&args).unwrap();
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    let unlike = AddVdevsArgs {
        pool: &ours.0,
        vdevs: PoolVdevs {
            storage: vec![VdevSpec::Device(Device::File(&o[5]))],
            ..PoolVdevs::default()
        },
        force: false,
        dry_run: false,
    };
    assert!(matches!(live.zfs.add_vdevs(&unlike), Err(Error::PoolRefused { .. })));
    assert_eq!(
        logged(&ours.0),
        [format!("zpool create {}", ours.0), format!("zpool add {}", ours.0)]
    );
}

#[test]
fn a_device_attached_replaced_and_detached_here_leaves_the_vdevs_that_zpool_leaves() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (cli, f, ours, o) = twins(&live, "attach", 2, mirror, our_mirror);
    run("zpool", &["attach", "-w", &cli.0, &f[0], &f[2]]);
    live.zfs
        .attach_vdev(&AttachVdevArgs {
            pool: &ours.0,
            device: &o[0],
            new_device: Device::File(&o[2]),
            rebuild: false,
            force: false,
        })
        .unwrap();
    wait(&live, &ours.0, WaitActivity::Resilver);
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    run("zpool", &["replace", "-w", &cli.0, &f[1], &f[3]]);
    live.zfs
        .replace_vdev(&ReplaceVdevArgs {
            pool: &ours.0,
            device: &o[1],
            new_device: Some(Device::File(&o[3])),
            rebuild: false,
        })
        .unwrap();
    wait(&live, &ours.0, WaitActivity::Replace);
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    run("zpool", &["detach", &cli.0, &f[2]]);
    let guid = run("zpool", &["get", "-Hp", "-o", "value", "guid", &ours.0, &o[2]]);
    let guid = guid.trim();
    live.zfs.detach_vdev(&ours.0, guid).unwrap();
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    for (pool, files) in [(&cli.0, &f), (&ours.0, &o)] {
        run("zpool", &["offline", pool, &files[0]]);
        run("rm", &["-f", &files[0]]);
        run("truncate", &["-s", "256M", &files[0]]);
    }
    run("zpool", &["replace", "-w", &cli.0, &f[0]]);
    live.zfs
        .replace_vdev(&ReplaceVdevArgs {
            pool: &ours.0,
            device: &o[0],
            new_device: None,
            rebuild: false,
        })
        .unwrap();
    wait(&live, &ours.0, WaitActivity::Replace);
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    assert_eq!(
        logged(&ours.0)[1..],
        [
            format!("zpool attach {} {} {}", ours.0, o[0], o[2]),
            format!("zpool replace {} {} {}", ours.0, o[1], o[3]),
            format!("zpool detach {} {guid}", ours.0),
            format!("zpool replace {} {}", ours.0, o[0]),
        ]
    );
}

#[test]
fn a_raidz_grown_here_by_its_name_leaves_the_vdevs_that_zpool_attach_leaves() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (cli, f, ours, o) = twins(&live, "expand", 3, raidz1, our_raidz1);
    run("zpool", &["attach", "-w", &cli.0, "raidz1-0", &f[3]]);
    live.zfs
        .attach_vdev(&AttachVdevArgs {
            pool: &ours.0,
            device: "raidz1-0",
            new_device: Device::File(&o[3]),
            rebuild: false,
            force: false,
        })
        .unwrap();
    wait(&live, &ours.0, WaitActivity::RaidzExpand);
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
}

#[test]
fn a_device_taken_offline_and_brought_online_here_is_left_as_zpool_leaves_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (cli, f, ours, o) = twins(&live, "online", 2, mirror, our_mirror);
    run("zpool", &["offline", "-t", &cli.0, &f[1]]);
    let offline = |temporary| OfflineDeviceArgs {
        pool: &ours.0,
        device: &o[1],
        temporary,
    };
    live.zfs.offline_device(&offline(true)).unwrap();
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    run("zpool", &["online", &cli.0, &f[1]]);
    let online = |expand| OnlineDeviceArgs {
        pool: &ours.0,
        device: &o[1],
        expand,
    };
    assert_eq!(live.zfs.online_device(&online(false)).unwrap(), VdevState::Healthy);
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    for files in [&f, &o] {
        for file in &files[..2] {
            run("truncate", &["-s", "512M", file]);
        }
    }
    for device in [&f[0], &f[1]] {
        run("zpool", &["online", "-e", &cli.0, device]);
    }
    for device in [&o[0], &o[1]] {
        let expanded = OnlineDeviceArgs {
            pool: &ours.0,
            device,
            expand: true,
        };
        assert_eq!(live.zfs.online_device(&expanded).unwrap(), VdevState::Healthy);
    }
    let size = |pool: &str| run("zpool", &["list", "-Hp", "-o", "size,expandsize", pool]);
    assert_eq!(size(&ours.0), size(&cli.0));
    run("zpool", &["offline", &cli.0, &f[1]]);
    live.zfs.offline_device(&offline(false)).unwrap();
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    assert_eq!(
        logged(&ours.0)[1..],
        [
            format!("zpool offline -t {} {}", ours.0, o[1]),
            format!("zpool online {} {}", ours.0, o[1]),
            format!("zpool online -e {} {}", ours.0, o[0]),
            format!("zpool online -e {} {}", ours.0, o[1]),
            format!("zpool offline {} {}", ours.0, o[1]),
        ]
    );
}

#[test]
fn a_vdev_removed_here_leaves_what_zpool_remove_leaves_and_a_cancel_of_no_removal_fails_alike() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (cli, f, ours, o) = twins(&live, "remove", 4, stripe, our_stripe);
    for device in [&f[1], &f[2], &f[3]] {
        run("zpool", &["remove", "-w", &cli.0, device]);
    }
    for device in [&o[1], &o[2], &o[3]] {
        live.zfs.remove_vdev(&ours.0, device).unwrap();
    }
    wait(&live, &ours.0, WaitActivity::Remove);
    assert_eq!(layout(&ours.0, &live), layout(&cli.0, &live));
    assert!(!zpool(&["remove", "-s", &cli.0]).status.success());
    let canceled = live.zfs.cancel_vdev_removal(&ours.0);
    assert_eq!(canceled.unwrap_err().errno(), Some(Errno(ENOANO)));
    assert_eq!(
        logged(&ours.0)[1..],
        [1, 2, 3].map(|at| format!("zpool remove {} {}", ours.0, o[at]))
    );
}

fn scan(pool: &str) -> String {
    let status = run("zpool", &["status", pool]);
    let line = status
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("scan: "))
        .unwrap_or("none")
        .to_owned();
    line.split(" in ").next().unwrap().to_owned()
}

#[test]
fn scans_started_and_stopped_here_leave_what_zpool_scrub_and_resilver_leave_and_log_what_they_did() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (cli, _, ours, _) = twins(&live, "scan", 2, mirror, our_mirror);
    let ours_scan = |scan| live.zfs.scan_pool(&ScanPoolArgs { pool: &ours.0, scan });
    for (words, scan_kind) in [
        (&["scrub", "-w"][..], PoolScan::Scrub),
        (&["scrub", "-w", "-C"][..], PoolScan::ScrubFromLastTxg),
    ] {
        let mut args = words.to_vec();
        args.push(&cli.0);
        run("zpool", &args);
        ours_scan(scan_kind).unwrap();
        wait(&live, &ours.0, WaitActivity::Scrub);
        assert_eq!(scan(&ours.0), scan(&cli.0), "{scan_kind:?}");
    }
    for (words, scan_kind) in [
        (&["scrub", "-p"][..], PoolScan::Pause),
        (&["scrub", "-e"][..], PoolScan::ErrorScrub),
    ] {
        let mut args = words.to_vec();
        args.push(&cli.0);
        assert!(zpool(&args).status.success(), "{words:?}");
        ours_scan(scan_kind).unwrap();
    }
    assert!(!zpool(&["scrub", "-s", &cli.0]).status.success());
    assert_eq!(ours_scan(PoolScan::Stop).unwrap_err().errno(), Some(Errno::ENOENT));
    run("zpool", &["resilver", &cli.0]);
    ours_scan(PoolScan::Resilver).unwrap();
    assert_eq!(scan(&ours.0), scan(&cli.0));
    assert_eq!(
        logged(&ours.0)[1..],
        [
            format!("zpool scrub {}", ours.0),
            format!("zpool scrub -C {}", ours.0),
            format!("zpool resilver {}", ours.0),
        ]
    );
}

fn trims(pool: &str) -> Vec<String> {
    let status = run("zpool", &["status", "-t", pool]);
    let (_, config) = status.split_once("config:").unwrap();
    config
        .lines()
        .filter_map(|line| line.split_once("  (")?.1.split_once(')'))
        .map(|(state, _)| state.split_once("% trimmed, ").map_or(state, |(_, state)| state))
        .map(|state| state.split(" at ").next().unwrap().to_owned())
        .collect()
}

fn fragment(pool: &str) {
    let names: Vec<String> = (0..32).map(|at| format!("f{at}")).collect();
    for (name, seed) in names.iter().zip(1..) {
        fill(pool, name, 1 << 19, seed);
    }
    run("zpool", &["sync", pool]);
    for name in names.iter().step_by(2) {
        std::fs::remove_file(mountpoint(pool).join(name)).unwrap();
    }
    settle(pool);
}

fn failed_devices(result: Result<(), Error>) -> Vec<(String, Errno)> {
    match result.unwrap_err() {
        Error::Ioctl(truenas_rlibzfs::truenas_zfs_ioctl::Error::ItemsFailed { failed, .. }) => failed,
        other => panic!("{other:?}"),
    }
}

#[test]
fn trims_started_suspended_resumed_and_canceled_here_are_left_as_zpool_trim_leaves_them() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (cli, f, ours, o) = twins(&live, "trim", 2, mirror, our_mirror);
    let mount = MountResourceArgs {
        resource: &ours.0,
        ..MountResourceArgs::default()
    };
    live.zfs.mount_resource(&mount).unwrap();
    fragment(&cli.0);
    fragment(&ours.0);
    let trim = |devices: &[&str], trim| {
        live.zfs.trim_pool(&TrimPoolArgs {
            pool: &ours.0,
            devices,
            trim,
        })
    };
    let by_cli = |words: &[&str]| zpool(&[&["trim"], words].concat()).status.success();
    let start = |rate| PoolTrim::Start { rate, secure: false };
    let states = |expected: [&str; 2]| {
        assert_eq!(trims(&ours.0), expected);
        assert_eq!(trims(&cli.0), expected);
    };

    assert!(by_cli(&["-r", "1", &cli.0]));
    trim(&[], start(1)).unwrap();
    states(["started", "started"]);
    assert!(by_cli(&["-s", &cli.0, &f[0]]));
    trim(&[&o[0]], PoolTrim::Suspend).unwrap();
    states(["suspended, started", "started"]);
    assert!(by_cli(&["-s", &cli.0, &f[1]]));
    trim(&[], PoolTrim::Suspend).unwrap();
    states(["suspended, started", "suspended, started"]);
    assert!(by_cli(&[&cli.0, &f[0]]));
    trim(&[&o[0]], start(0)).unwrap();
    states(["started", "suspended, started"]);
    assert!(!by_cli(&[&cli.0, &f[0], &f[1]]));
    let failed = failed_devices(trim(&[&o[0], &o[1]], start(0)));
    assert_eq!(failed, [(o[0].clone(), Errno::EBUSY)]);
    states(["started", "started"]);
    assert!(by_cli(&["-c", &cli.0, &f[0]]));
    trim(&[&o[0]], PoolTrim::Cancel).unwrap();
    states(["untrimmed", "started"]);
    assert!(by_cli(&["-c", &cli.0, &f[1]]));
    trim(&[], PoolTrim::Cancel).unwrap();
    states(["untrimmed", "untrimmed"]);
    let idle = trim(&[], PoolTrim::Cancel).unwrap_err();
    assert_eq!(idle.errno(), Some(Errno::ESRCH));
    assert_eq!(
        failed_devices(trim(&[&o[1]], PoolTrim::Suspend)),
        [(o[1].clone(), Errno::ESRCH)]
    );

    run("zpool", &["offline", "-t", &cli.0, &f[1]]);
    live.zfs
        .offline_device(&OfflineDeviceArgs {
            pool: &ours.0,
            device: &o[1],
            temporary: true,
        })
        .unwrap();
    assert!(!by_cli(&["-w", &cli.0]));
    assert_eq!(failed_devices(trim(&[], start(0))), [(o[1].clone(), Errno::EROFS)]);
    run("zpool", &["wait", "-t", "trim", &cli.0]);
    wait(&live, &ours.0, WaitActivity::Trim(None));
    states(["completed", "untrimmed"]);
    let lines: Vec<String> = logged(&ours.0)
        .into_iter()
        .filter(|line| line.starts_with("zpool trim"))
        .collect();
    assert_eq!(
        lines,
        [
            format!("zpool trim -r 1 {}", ours.0),
            format!("zpool trim -s {} {}", ours.0, o[0]),
            format!("zpool trim -s {}", ours.0),
            format!("zpool trim {} {}", ours.0, o[0]),
            format!("zpool trim -c {} {}", ours.0, o[0]),
            format!("zpool trim -c {}", ours.0),
        ]
    );
}

#[test]
fn a_trim_of_a_whole_pool_passes_over_a_disk_that_cannot_trim_and_a_trim_by_name_fails_for_that_disk_alone() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (pool, files) = ScratchPool::files(&live, "trim-mixed", 2, "256M");
    let disk = Loop::new(&files[0], "512");
    let queue = disk.0.replace("/dev/", "/sys/block/") + "/queue/discard_max_bytes";
    std::fs::write(queue, "0").unwrap();
    let mut args = CreatePoolArgs::new(
        &pool,
        PoolVdevs {
            storage: vec![
                VdevSpec::Device(Device::Disk(&disk.0)),
                VdevSpec::Device(Device::File(&files[1])),
            ],
            ..PoolVdevs::default()
        },
    );
    args.force = true;
    let ours = ScratchPool::create(&live, &mut args);
    let trim = |devices: &[&str]| {
        live.zfs.trim_pool(&TrimPoolArgs {
            pool: &ours.0,
            devices,
            trim: PoolTrim::Start { rate: 0, secure: false },
        })
    };
    assert_eq!(
        failed_devices(trim(&[&disk.0, &files[1]])),
        [(disk.0.clone(), Errno::ENOTSUP)]
    );
    for at in 0..2 {
        if at == 1 {
            trim(&[]).unwrap();
        }
        wait(&live, &ours.0, WaitActivity::Trim(None));
        assert_eq!(trims(&ours.0), ["trim unsupported", "completed"]);
    }
}

#[test]
fn clears_syncs_prefetches_and_waits_here_succeed_and_log_what_zpool_logs() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (ours, o) = lone(&live, "misc");
    let clear = |device| {
        live.zfs
            .clear_pool_errors(&ClearPoolErrorsArgs { pool: &ours.0, device })
    };
    clear(None).unwrap();
    clear(Some(&o[1])).unwrap();
    live.zfs.sync_pool(&ours.0).unwrap();
    live.zfs.prefetch_pool(&ours.0).unwrap();
    let waited = live
        .zfs
        .wait_for_activity(&WaitForActivityArgs {
            pool: &ours.0,
            activity: WaitActivity::Initialize(None),
        })
        .unwrap();
    assert!(!waited);
    assert_eq!(
        logged(&ours.0)[1..],
        [
            format!("zpool clear {}", ours.0),
            format!("zpool clear {} {}", ours.0, o[1]),
            format!("zpool prefetch {}", ours.0),
        ]
    );
    let gone = format!("{}-gone", live.pool);
    assert!(matches!(
        live.zfs.clear_pool_errors(&ClearPoolErrorsArgs {
            pool: &gone,
            device: None
        }),
        Err(Error::NoSuchPool(_))
    ));
}

fn feature_states(pool: &str) -> Vec<String> {
    run("zpool", &["get", "-H", "-o", "property,value", "all", pool])
        .lines()
        .filter(|line| line.starts_with("feature@"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_pool_upgraded_here_has_the_features_that_zpool_upgrade_gives_its_twin() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    for (side, opts) in [
        ("legacy", &["-o", "version=28"][..]),
        ("compat", &["-d", "-o", "compatibility=openzfs-2.1-linux"][..]),
    ] {
        let (cli_name, f) = ScratchPool::files(&live, &format!("cli-up-{side}"), 1, "128M");
        let (our_name, o) = ScratchPool::files(&live, &format!("ours-up-{side}"), 1, "128M");
        let cli = CliPool::create(&live, &cli_name, opts, &[f[0].as_str()]);
        let mut args = CreatePoolArgs::new(
            &our_name,
            PoolVdevs {
                storage: vec![VdevSpec::Device(Device::File(&o[0]))],
                ..PoolVdevs::default()
            },
        );
        if side == "legacy" {
            args.set("version", 28).unwrap();
        } else {
            args.set("compatibility", "openzfs-2.1-linux").unwrap();
            for feature in truenas_rlibzfs::features() {
                args.feature(feature.name, false).unwrap();
            }
        }
        let ours = ScratchPool::create(&live, &mut args);
        run("zpool", &["upgrade", &cli.0]);
        let upgrade = |pool: &str, dry_run| live.zfs.upgrade_pool(&UpgradePoolArgs { pool, dry_run }).unwrap();
        let planned = upgrade(&ours.0, true);
        assert!(!planned.is_empty(), "{side}");
        assert_eq!(upgrade(&ours.0, false), planned, "{side}");
        assert!(
            upgrade(&ours.0, true).is_empty() && upgrade(&cli.0, true).is_empty(),
            "{side}"
        );
        assert_eq!(feature_states(&ours.0), feature_states(&cli.0), "{side}");
        let version = |pool: &str| run("zpool", &["get", "-Hp", "-o", "value", "version", pool]);
        assert_eq!(version(&ours.0), version(&cli.0), "{side}");
        assert_eq!(logged(&ours.0).last().unwrap(), &format!("zpool upgrade {}", ours.0));
    }
}

#[test]
fn an_age_that_reaches_back_before_1970_is_refused_here_so_that_later_prunes_still_run() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (ours, _) = lone(&live, "prune");
    run("zfs", &["set", "dedup=on", &ours.0]);
    run("zfs", &["mount", &ours.0]);
    let value = |prop| run("zfs", &["get", "-Hp", "-o", "value", prop, &ours.0]);
    assert_eq!(value("mounted").trim(), "yes");
    let data = format!("of={}/data", value("mountpoint").trim());
    run("dd", &["if=/dev/urandom", &data, "bs=128k", "count=64"]);
    run("zpool", &["sync", &ours.0]);
    let prune = |prune| {
        live.zfs
            .prune_dedup_table(&PruneDedupTableArgs { pool: &ours.0, prune })
    };
    let ancient = DedupPrune::OlderThanDays(1_000_000);
    assert!(matches!(
        prune(ancient),
        Err(Error::PoolRefused {
            reason: PoolRefusal::PruneAmount,
            ..
        })
    ));
    prune(DedupPrune::Percentage(10)).unwrap();
    prune(DedupPrune::OlderThanDays(1)).unwrap();
    assert_eq!(
        logged(&ours.0)[1..],
        [
            format!("zpool ddtprune -p 10 {}", ours.0),
            format!("zpool ddtprune -d 1 {}", ours.0)
        ]
    );
}

#[test]
fn a_user_without_permission_is_refused_each_pool_change_with_eperm() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let pool = live.pool.as_str();
    let pools = live
        .zfs
        .pool(&truenas_rlibzfs::PoolArgs {
            name: pool,
            props: truenas_rlibzfs::PoolPropSet::default(),
            want: truenas_rlibzfs::PoolMask::CONFIG,
        })
        .unwrap();
    let config = pools.config().unwrap();
    let guid = config.vdev_tree.children[0].guid.to_string();
    let device = guid.as_str();
    let eperm = Some(Errno::EPERM);
    let new = format!("/var/tmp/{pool}/never");
    let results = [
        live.zfs
            .add_vdevs(&AddVdevsArgs {
                pool,
                vdevs: PoolVdevs {
                    cache: vec![Device::File(&new)],
                    ..PoolVdevs::default()
                },
                force: true,
                dry_run: false,
            })
            .map(drop),
        live.zfs
            .attach_vdev(&AttachVdevArgs {
                pool,
                device,
                new_device: Device::File(&new),
                rebuild: false,
                force: true,
            })
            .map(drop),
        live.zfs.detach_vdev(pool, device),
        live.zfs.remove_vdev(pool, device),
        live.zfs.cancel_vdev_removal(pool),
        live.zfs
            .online_device(&OnlineDeviceArgs {
                pool,
                device,
                expand: false,
            })
            .map(drop),
        live.zfs.offline_device(&OfflineDeviceArgs {
            pool,
            device,
            temporary: true,
        }),
        live.zfs.clear_pool_errors(&ClearPoolErrorsArgs { pool, device: None }),
        live.zfs.scan_pool(&ScanPoolArgs {
            pool,
            scan: PoolScan::Stop,
        }),
        live.zfs.trim_pool(&TrimPoolArgs {
            pool,
            devices: &[],
            trim: PoolTrim::Start { rate: 0, secure: false },
        }),
        live.zfs.prefetch_pool(pool),
        live.zfs.prune_dedup_table(&PruneDedupTableArgs {
            pool,
            prune: DedupPrune::Percentage(1),
        }),
    ];
    for (at, result) in results.into_iter().enumerate() {
        assert_eq!(result.unwrap_err().errno(), eperm, "call {at}");
    }
    live.zfs.sync_pool(pool).unwrap();
    live.zfs
        .wait_for_activity(&WaitForActivityArgs {
            pool,
            activity: WaitActivity::Free,
        })
        .unwrap();
}
