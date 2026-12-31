// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::Ioc;
use truenas_zfs_ioctl::testing::{enum_body, put_nvlist, zfs_define, zfs_source};

use super::*;
use crate::features::every_feature_but;
use crate::pool::topology::tests::{
    Fake, Log, Sent, changes, device_refusal, files, history, pool, pool_at, pool_of, reads, vdev,
};
use crate::pool::{
    SPA_VERSION_BEFORE_FEATURES, SPA_VERSION_HOLES, SPA_VERSION_INITIAL, SPA_VERSION_REFRESERVATION,
    SPA_VERSION_USERREFS,
};

fn list(pairs: &[(&str, NvValue)]) -> Option<NvList> {
    let mut list = NvList::new();
    for (name, value) in pairs {
        list.push(name, value.clone()).unwrap();
    }
    Some(list)
}

fn lines(log: &Log) -> Vec<String> {
    changes(log).into_iter().filter_map(|sent| sent.history).collect()
}

#[test]
fn an_online_sends_expand_only_when_asked_and_returns_the_state_the_kernel_copies_back() {
    let mut fake = Fake::new(pool());
    fake.online_state = 6;
    let (zfs, log) = fake.kernel();
    let mut args = OnlineDeviceArgs {
        pool: "tank",
        device: "/f11",
        expand: false,
    };
    assert_eq!(zfs.online_device(&args).unwrap(), VdevState::Degraded);
    args.expand = true;
    zfs.online_device(&args).unwrap();
    let sent: Vec<(u64, u64, u64)> = changes(&log)
        .iter()
        .filter(|sent| sent.ioc == Some(Ioc::VdevSetState))
        .map(|sent| (sent.guid, sent.cookie, sent.obj))
        .collect();
    assert_eq!(sent, [(11, 7, 0), (11, 7, 8)]);
    assert_eq!(
        lines(&log),
        ["p: zpool online tank /f11", "p: zpool online -e tank /f11"]
    );
}

#[test]
fn a_cache_device_is_not_expanded_and_not_brought_online_where_the_pool_expands_its_devices() {
    let online = |zfs: &Zfs, device, expand| {
        zfs.online_device(&OnlineDeviceArgs {
            pool: "tank",
            device,
            expand,
        })
    };
    let (zfs, log) = Fake::new(pool()).kernel();
    assert_eq!(device_refusal(online(&zfs, "/cache", true)), DeviceRefusal::CacheExpand);
    assert_eq!(device_refusal(online(&zfs, "/spare", false)), DeviceRefusal::HotSpare);
    assert_eq!(changes(&log), []);
    online(&zfs, "/cache", false).unwrap();
    assert_eq!(reads(&log, Ioc::PoolGetProps), 1);
    let (autoexpand, log) = Fake::new(pool()).prop("autoexpand", 1u64).kernel();
    assert_eq!(
        device_refusal(online(&autoexpand, "/cache", false)),
        DeviceRefusal::CacheExpand
    );
    online(&autoexpand, "/f11", false).unwrap();
    assert_eq!(reads(&log, Ioc::PoolGetProps), 1);
}

#[test]
fn an_offline_sends_temporary_where_the_kernel_reads_it_and_takes_no_available_spare_offline() {
    let (zfs, log) = Fake::new(pool()).kernel();
    let mut args = OfflineDeviceArgs {
        pool: "tank",
        device: "/cache",
        temporary: false,
    };
    zfs.offline_device(&args).unwrap();
    args.device = "/f11";
    args.temporary = true;
    zfs.offline_device(&args).unwrap();
    args.device = "/spare";
    assert_eq!(device_refusal(zfs.offline_device(&args)), DeviceRefusal::HotSpare);
    let sent: Vec<(u64, u64, u64)> = changes(&log)
        .iter()
        .filter(|sent| sent.ioc == Some(Ioc::VdevSetState))
        .map(|sent| (sent.guid, sent.cookie, sent.obj))
        .collect();
    assert_eq!(sent, [(41, 2, 0), (11, 2, 1)]);
    assert_eq!(
        lines(&log),
        ["p: zpool offline tank /cache", "p: zpool offline -t tank /f11"]
    );
}

#[test]
fn a_pool_wide_clear_reads_nothing_first_and_a_device_s_clear_sends_its_guid() {
    let (zfs, log) = Fake::new(pool()).kernel();
    let mut args = ClearPoolErrorsArgs {
        pool: "tank",
        device: None,
    };
    zfs.clear_pool_errors(&args).unwrap();
    assert_eq!(reads(&log, Ioc::PoolStats), 0);
    args.device = Some("/f12");
    zfs.clear_pool_errors(&args).unwrap();
    args.device = Some("/cache");
    zfs.clear_pool_errors(&args).unwrap();
    args.device = Some("/spare");
    assert_eq!(device_refusal(zfs.clear_pool_errors(&args)), DeviceRefusal::HotSpare);
    let guids: Vec<u64> = changes(&log)
        .iter()
        .filter(|sent| sent.ioc == Some(Ioc::Clear))
        .map(|sent| sent.guid)
        .collect();
    assert_eq!(guids, [0, 12, 41]);
    assert_eq!(
        lines(&log),
        [
            "p: zpool clear tank",
            "p: zpool clear tank /f12",
            "p: zpool clear tank /cache"
        ]
    );
}

#[test]
fn a_clear_of_a_pool_that_is_not_imported_is_no_such_pool_though_the_kernel_says_eio() {
    let (zfs, _) = Fake::new(pool()).failing(Ioc::Clear, Errno::EIO).kernel();
    let clear = |pool| zfs.clear_pool_errors(&ClearPoolErrorsArgs { pool, device: None });
    assert!(matches!(clear("gone"), Err(Error::NoSuchPool(pool)) if pool == "gone"));
    assert!(matches!(clear("tank"), Err(Error::Ioctl(e)) if e.errno() == Some(Errno::EIO)));
}

#[test]
fn each_scan_sends_its_function_and_command_and_logs_the_zpool_command_that_does_the_same() {
    let cases = [
        (PoolScan::Scrub, 1, 0, "zpool scrub tank"),
        (PoolScan::ScrubFromLastTxg, 1, 2, "zpool scrub -C tank"),
        (PoolScan::ErrorScrub, 3, 0, "zpool scrub -e tank"),
        (PoolScan::Pause, 1, 1, "zpool scrub -p tank"),
        (PoolScan::Stop, 0, 0, "zpool scrub -s tank"),
        (PoolScan::Resilver, 2, 0, "zpool resilver tank"),
    ];
    for (scan, func, command, line) in cases {
        let (zfs, log) = Fake::new(pool()).kernel();
        zfs.scan_pool(&ScanPoolArgs { pool: "tank", scan }).unwrap();
        let sent = changes(&log);
        let expected = list(&[
            ("scan_type", NvValue::Uint64(func)),
            ("scan_command", NvValue::Uint64(command)),
        ]);
        assert_eq!(sent[0].list, expected, "{scan:?}");
        assert_eq!(sent[1], history(line));
    }
}

#[test]
fn an_error_scrub_without_an_error_log_and_a_pause_without_a_scrub_are_done_and_logged_nowhere() {
    let scan = |zfs: &Zfs, pool, scan| zfs.scan_pool(&ScanPoolArgs { pool, scan });
    let errno = |result: Result<(), Error>| result.unwrap_err().errno();
    let (canceled, log) = Fake::new(pool()).failing(Ioc::PoolScrub, Errno::ECANCELED).kernel();
    scan(&canceled, "tank", PoolScan::ErrorScrub).unwrap();
    scan(&canceled, "tank", PoolScan::Scrub).unwrap();
    assert_eq!(errno(scan(&canceled, "tank", PoolScan::Pause)), Some(Errno::ECANCELED));
    assert_eq!(
        errno(scan(&canceled, "tank", PoolScan::ScrubFromLastTxg)),
        Some(Errno::ECANCELED)
    );
    let (missing, missing_log) = Fake::new(pool()).failing(Ioc::PoolScrub, Errno::ENOENT).kernel();
    scan(&missing, "tank", PoolScan::Pause).unwrap();
    assert_eq!(errno(scan(&missing, "tank", PoolScan::Stop)), Some(Errno::ENOENT));
    assert!(matches!(
        scan(&missing, "gone", PoolScan::Pause),
        Err(Error::NoSuchPool(_))
    ));
    assert_eq!((lines(&log), lines(&missing_log)), (vec![], vec![]));
}

fn pool_with(scan: &[(usize, u64)], rebuild_state: u64) -> NvList {
    let mut words = vec![0u64; 22];
    for &(at, word) in scan {
        words[at] = word;
    }
    let mut rebuilt = vdev("mirror", 1, 2, &[], files(21, 2));
    let mut rebuild = vec![0u64; 13];
    rebuild[0] = rebuild_state;
    rebuilt.push("org.openzfs:rebuild_stats", rebuild).unwrap();
    let mut config = pool_of(5000, vec![vdev("mirror", 0, 1, &[], files(11, 2)), rebuilt]);
    let Some(NvValue::Nvlist(root)) = config.get("vdev_tree") else {
        panic!("{config:?}")
    };
    let mut root = root.clone();
    root.push("scan_stats", words).unwrap();
    config.add("vdev_tree", root).unwrap();
    config
}

fn scan_error(config: NvList, scan: PoolScan, errno: Errno) -> Error {
    let (zfs, log) = Fake::new(config).failing(Ioc::PoolScrub, errno).kernel();
    let error = zfs.scan_pool(&ScanPoolArgs { pool: "tank", scan }).unwrap_err();
    assert_eq!(error.errno(), Some(errno), "{error:?}");
    assert_eq!(lines(&log), Vec::<String>::new());
    error
}

fn pool_refusal(error: Error) -> PoolRefusal {
    match error {
        Error::PoolRefused { reason, .. } => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_scan_that_the_kernel_refuses_as_busy_names_what_is_in_its_way_and_keeps_the_errno_once_that_has_ended() {
    let cases = [
        (pool_with(&[(0, 1), (1, 1)], 0), PoolRefusal::Scrubbing),
        (pool_with(&[(0, 1), (1, 1), (11, 9)], 0), PoolRefusal::ScrubPaused),
        (pool_with(&[(0, 2), (1, 1)], 0), PoolRefusal::Resilvering),
        (
            pool_with(&[(0, 1), (1, 2), (15, 3), (16, 4)], 0),
            PoolRefusal::ErrorScrubbing,
        ),
        (
            pool_with(&[(15, 3), (16, 4), (21, 9)], 0),
            PoolRefusal::ErrorScrubPaused,
        ),
        (
            pool_with(&[(0, 2), (1, 1), (15, 3), (16, 4), (21, 9)], 0),
            PoolRefusal::Resilvering,
        ),
        (
            pool_with(&[(0, 1), (1, 2), (15, 3), (16, 2)], 1),
            PoolRefusal::Rebuilding,
        ),
    ];
    for (config, reason) in cases {
        let error = scan_error(config, PoolScan::Scrub, Errno::EBUSY);
        assert_eq!(pool_refusal(error), reason);
    }
    let ended = pool_with(&[(0, 1), (1, 2), (15, 3), (16, 2)], 3);
    let error = scan_error(ended, PoolScan::Scrub, Errno::EBUSY);
    assert!(matches!(error, Error::Ioctl(_)), "{error:?}");
}

#[test]
fn a_stop_with_nothing_to_stop_and_a_scan_whose_feature_is_off_are_refused_with_that_reason() {
    for (scan, errno, reason) in [
        (PoolScan::Stop, Errno::ENOENT, PoolRefusal::NotScrubbing),
        (
            PoolScan::Resilver,
            Errno::ENOTSUP,
            PoolRefusal::NeedsFeature("resilver_defer"),
        ),
        (
            PoolScan::ErrorScrub,
            Errno::ENOTSUP,
            PoolRefusal::NeedsFeature("head_errlog"),
        ),
    ] {
        assert_eq!(pool_refusal(scan_error(pool(), scan, errno)), reason);
    }
}

const START: PoolTrim = PoolTrim::Start { rate: 0, secure: false };

fn trim(zfs: &Zfs, devices: &[&str], trim: PoolTrim) -> Result<(), Error> {
    zfs.trim_pool(&TrimPoolArgs {
        pool: "tank",
        devices,
        trim,
    })
}

fn trimmed_vdevs(sent: &Sent) -> Vec<(String, u64)> {
    let vdevs = sent.list.as_ref().unwrap().lookup::<&NvList>("trim_vdevs").unwrap();
    vdevs
        .iter()
        .map(|pair| {
            let NvValue::Uint64(guid) = pair.value() else {
                panic!("{pair:?}");
            };
            (pair.name_str().unwrap().to_owned(), *guid)
        })
        .collect()
}

fn leaf(guid: u64, state: u64, notsup: bool, trim_state: u64) -> NvList {
    let mut stats = vec![0u64; 48];
    stats[1] = state;
    stats[36] = u64::from(notsup);
    stats[39] = trim_state;
    let mut leaf = vdev("disk", guid, guid, &[], Vec::new());
    leaf.push_string("path", &format!("/dev/d{guid}")).unwrap();
    leaf.push("vdev_stats", stats).unwrap();
    leaf
}

#[test]
fn each_trim_sends_its_command_with_each_device_once_and_logs_the_zpool_command_that_does_the_same() {
    let cases = [
        (START, &["/f11"][..], (0, 0, false), "zpool trim tank /f11"),
        (
            PoolTrim::Start { rate: 5, secure: true },
            &["/f12", "/f11", "0xc"],
            (0, 5, true),
            "zpool trim -d -r 5 tank /f12 /f11 0xc",
        ),
        (PoolTrim::Cancel, &["/f11"], (1, 0, false), "zpool trim -c tank /f11"),
        (PoolTrim::Suspend, &["/f11"], (2, 0, false), "zpool trim -s tank /f11"),
    ];
    for (what, devices, (command, rate, secure), line) in cases {
        let (zfs, log) = Fake::new(pool()).kernel();
        trim(&zfs, devices, what).unwrap();
        let mut vdevs = NvList::new();
        for (name, guid) in [("/f12", 12), ("/f11", 11u64)] {
            if devices.contains(&name) {
                vdevs.push(name, guid).unwrap();
            }
        }
        let trim = Sent {
            ioc: Some(Ioc::PoolTrim),
            list: list(&[
                ("trim_command", NvValue::Uint64(command)),
                ("trim_vdevs", vdevs.into()),
                ("trim_rate", NvValue::Uint64(rate)),
                ("trim_secure", NvValue::BooleanValue(secure)),
            ]),
            ..Sent::default()
        };
        assert_eq!(changes(&log), [trim, history(line)]);
    }
}

#[test]
fn a_trim_of_a_whole_pool_takes_the_devices_it_is_for_and_never_a_hole_a_removed_vdev_a_spare_or_a_cache() {
    let (none, active, suspended, complete) = (0, 1, 3, 4);
    let (offline, degraded, healthy) = (2, 6, 7);
    let mirror = vec![
        leaf(11, healthy, false, active),
        leaf(12, degraded, true, none),
        leaf(13, offline, true, none),
    ];
    let tops = vec![
        vdev("mirror", 0, 1, &[], mirror),
        vdev("indirect", 1, 2, &[], Vec::new()),
        leaf(21, healthy, false, suspended),
        vdev("hole", 3, 4, &[("is_hole", 1)], Vec::new()),
        leaf(22, healthy, false, complete),
    ];
    let cases = [
        (START, &[11, 13, 21, 22][..], "zpool trim tank"),
        (
            PoolTrim::Start { rate: 0, secure: true },
            &[11, 12, 13, 21, 22],
            "zpool trim -d tank",
        ),
        (PoolTrim::Suspend, &[11], "zpool trim -s tank"),
        (PoolTrim::Cancel, &[11, 21], "zpool trim -c tank"),
    ];
    for (what, guids, line) in cases {
        let (zfs, log) = Fake::new(pool_of(5000, tops.clone())).kernel();
        trim(&zfs, &[], what).unwrap();
        let sent = changes(&log);
        let expected: Vec<(String, u64)> = guids.iter().map(|guid| (format!("/dev/d{guid}"), *guid)).collect();
        assert_eq!(trimmed_vdevs(&sent[0]), expected, "{what:?}");
        assert_eq!(sent[1], history(line));
    }
}

#[test]
fn a_trim_with_no_device_to_take_or_one_that_zpool_does_not_trim_is_refused_and_nothing_is_sent() {
    let (zfs, log) = Fake::new(pool_of(5000, vec![leaf(11, 7, true, 0), leaf(12, 7, true, 4)])).kernel();
    let refusals = [
        (START, PoolRefusal::NoTrimSupport, Errno::ENOTSUP),
        (PoolTrim::Suspend, PoolRefusal::NotTrimming, Errno::ESRCH),
        (PoolTrim::Cancel, PoolRefusal::NotTrimming, Errno::ESRCH),
    ];
    for (what, expected, errno) in refusals {
        let err = trim(&zfs, &[], what).unwrap_err();
        assert_eq!(err.errno(), Some(errno));
        assert!(
            matches!(&err, Error::PoolRefused { pool, reason } if pool == "tank" && *reason == expected),
            "{err:?}"
        );
    }
    for (device, reason) in [
        ("/spare", DeviceRefusal::HotSpare),
        ("/cache", DeviceRefusal::CacheDevice),
        ("/dev/d13", DeviceRefusal::NotFound),
    ] {
        assert_eq!(device_refusal(trim(&zfs, &["/dev/d11", device], START)), reason);
    }
    assert_eq!(changes(&log), []);
}

#[test]
fn the_devices_that_a_trim_fails_for_have_the_names_the_caller_gave_them_or_their_paths_and_no_line_is_logged() {
    let config = pool();
    let zfs = Zfs::fake_logging(Some("p: "), move |ioc, cmd, _, dst| match ioc {
        Ioc::PoolStats => {
            cmd.zc_cookie = 0;
            put_nvlist(cmd, dst, &config)
        }
        Ioc::PoolTrim => {
            let failed = list(&[("11", NvValue::Int64(16)), ("12", NvValue::Int64(30))]).unwrap();
            put_nvlist(cmd, dst, &list(&[("trim_vdevs", failed.into())]).unwrap())?;
            Err(Errno::EINVAL)
        }
        other => panic!("{other} was sent"),
    });
    for (devices, names) in [(&["0xb", "/f12"][..], ["0xb", "/f12"]), (&[], ["/f11", "/f12"])] {
        let err = trim(&zfs, devices, START).unwrap_err();
        let Error::Ioctl(truenas_zfs_ioctl::Error::ItemsFailed { failed, .. }) = &err else {
            panic!("{err:?}");
        };
        let expected = [(names[0].to_owned(), Errno::EBUSY), (names[1].to_owned(), Errno::EROFS)];
        assert_eq!(*failed, expected);
    }
}

#[test]
fn a_sync_does_not_force_and_logs_nothing_since_the_kernel_takes_no_line_after_it() {
    let (zfs, log) = Fake::new(pool()).kernel();
    zfs.sync_pool("tank").unwrap();
    let sync = Sent {
        ioc: Some(Ioc::PoolSync),
        list: list(&[("force", NvValue::BooleanValue(false))]),
        ..Sent::default()
    };
    assert_eq!(changes(&log), [sync]);
}

#[test]
fn a_wait_sends_each_activity_s_number_with_its_vdev_and_returns_whether_it_waited() {
    let cases = [
        (WaitActivity::CheckpointDiscard, 0, None),
        (WaitActivity::Free, 1, None),
        (WaitActivity::Initialize(Some(11)), 2, Some(11)),
        (WaitActivity::Initialize(None), 2, None),
        (WaitActivity::Replace, 3, None),
        (WaitActivity::Remove, 4, None),
        (WaitActivity::Resilver, 5, None),
        (WaitActivity::Scrub, 6, None),
        (WaitActivity::Trim(Some(12)), 7, Some(12)),
        (WaitActivity::RaidzExpand, 8, None),
    ];
    for (activity, number, tag) in cases {
        let (zfs, log) = Fake::new(pool()).kernel();
        let waited = zfs
            .wait_for_activity(&WaitForActivityArgs { pool: "tank", activity })
            .unwrap();
        assert!(waited);
        let mut expected = vec![("wait_activity", NvValue::Int32(number))];
        if let Some(tag) = tag {
            expected.push(("wait_tag", NvValue::Uint64(tag)));
        }
        let sent = changes(&log);
        assert_eq!(sent.len(), 1, "{activity:?}");
        assert_eq!(sent[0].list, list(&expected), "{activity:?}");
    }
}

#[test]
fn a_wait_a_signal_interrupts_is_asked_for_again_until_the_activity_ends_and_counts_as_one_that_waited() {
    let wait = |signals: usize| {
        let waits = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&waits);
        let zfs = Zfs::fake(move |ioc, cmd, _, dst| {
            assert_eq!(ioc, Ioc::Wait);
            if counted.fetch_add(1, Ordering::SeqCst) < signals {
                return Err(Errno::EINTR);
            }
            let mut ended = NvList::new();
            ended.push("wait_waited", false).unwrap();
            put_nvlist(cmd, dst, &ended)
        });
        let args = WaitForActivityArgs {
            pool: "tank",
            activity: WaitActivity::Scrub,
        };
        (zfs.wait_for_activity(&args).unwrap(), waits.load(Ordering::SeqCst))
    };
    assert_eq!(wait(0), (false, 1));
    assert_eq!(wait(2), (true, 3));
}

#[test]
fn a_prefetch_reads_the_dedup_table_then_the_block_reference_table_and_logs_once() {
    let (zfs, log) = Fake::new(pool()).kernel();
    zfs.prefetch_pool("tank").unwrap();
    let prefetch = |kind| Sent {
        ioc: Some(Ioc::PoolPrefetch),
        list: list(&[("prefetch_type", NvValue::Int32(kind))]),
        ..Sent::default()
    };
    assert_eq!(
        changes(&log),
        [prefetch(1), prefetch(2), history("zpool prefetch tank")]
    );
}

#[test]
fn a_prune_by_age_sends_the_seconds_the_kernel_takes_and_amounts_out_of_range_go_unsent() {
    let (zfs, log) = Fake::new(pool()).kernel();
    let prune = |prune| zfs.prune_dedup_table(&PruneDedupTableArgs { pool: "tank", prune });
    prune(DedupPrune::OlderThanDays(30)).unwrap();
    prune(DedupPrune::Percentage(100)).unwrap();
    let sent: Vec<Option<NvList>> = changes(&log)
        .into_iter()
        .filter(|sent| sent.ioc == Some(Ioc::DdtPrune))
        .map(|sent| sent.list)
        .collect();
    let expected = |unit, amount| {
        list(&[
            ("ddt_prune_unit", NvValue::Int32(unit)),
            ("ddt_prune_amount", NvValue::Uint64(amount)),
        ])
    };
    assert_eq!(sent, [expected(1, 30 * 86_400), expected(2, 100)]);
    assert_eq!(
        lines(&log),
        ["p: zpool ddtprune -d 30 tank", "p: zpool ddtprune -p 100 tank"]
    );
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
    let refused = [
        DedupPrune::Percentage(0),
        DedupPrune::Percentage(101),
        DedupPrune::OlderThanDays(0),
        DedupPrune::OlderThanDays(now / 86_400 + 1),
        DedupPrune::OlderThanDays(u64::MAX),
    ];
    let before = changes(&log).len();
    for amount in refused {
        assert!(
            matches!(
                prune(amount),
                Err(Error::PoolRefused {
                    reason: PoolRefusal::PruneAmount,
                    ..
                })
            ),
            "{amount:?}"
        );
    }
    assert_eq!(changes(&log).len(), before);
}

fn upgraded(
    version: u64,
    enabled: &[&str],
    compatibility: Option<&str>,
    dry_run: bool,
) -> (Result<PoolUpgrade, Error>, Vec<Sent>) {
    let mut config = pool_at(version);
    if !enabled.is_empty() {
        let mut stats = NvList::new();
        for name in enabled {
            let feature = features().iter().find(|feature| feature.name == *name).unwrap();
            stats.push(feature.guid, 0u64).unwrap();
        }
        config.push("feature_stats", stats).unwrap();
    }
    let mut fake = Fake::new(config);
    if let Some(compatibility) = compatibility {
        fake = fake.prop("compatibility", std::ffi::CString::new(compatibility).unwrap());
    }
    let (zfs, log) = fake.kernel();
    (
        zfs.upgrade_pool(&UpgradePoolArgs { pool: "tank", dry_run }),
        changes(&log),
    )
}

fn features_enabled(sent: &[Sent]) -> Vec<&str> {
    sent.iter()
        .filter(|sent| sent.ioc == Some(Ioc::PoolSetProps))
        .map(|sent| {
            let pairs: Vec<_> = sent.list.as_ref().unwrap().iter().collect();
            assert_eq!(pairs.len(), 1, "{sent:?}");
            assert_eq!(*pairs[0].value(), NvValue::Uint64(0), "{sent:?}");
            pairs[0].name_str().unwrap().strip_prefix("feature@").unwrap()
        })
        .collect()
}

#[test]
fn an_upgrade_enables_what_compatibility_allows_and_the_pool_lacks_one_at_a_time_but_not_what_zpool_upgrade_skips() {
    let no_upgrade: Vec<&str> = features()
        .iter()
        .filter(|feature| feature.flags.contains(FeatureFlags::NO_UPGRADE))
        .map(|feature| feature.name)
        .collect();
    assert!(!no_upgrade.is_empty());
    let (result, sent) = upgraded(5000, &["async_destroy"], None, false);
    let mut left = no_upgrade.clone();
    left.push("async_destroy");
    assert_eq!(result.unwrap().features, every_feature_but(&left));
    assert_eq!(features_enabled(&sent), every_feature_but(&left));
    assert_eq!(sent.len(), every_feature_but(&left).len() + 1, "{sent:?}");
    assert_eq!(sent.last().unwrap(), &history("zpool upgrade tank"));
    let (result, sent) = upgraded(28, &[], None, false);
    assert!(result.unwrap().feature_flags);
    assert_eq!((sent[0].ioc, sent[0].cookie), (Some(Ioc::PoolUpgrade), 5000));
    assert_eq!(features_enabled(&sent[1..]), every_feature_but(&no_upgrade));
    let (zfs, log) = Fake::new(pool_at(5000))
        .failing(Ioc::PoolSetProps, Errno::ENOSPC)
        .kernel();
    let args = UpgradePoolArgs {
        pool: "tank",
        dry_run: false,
    };
    assert_eq!(zfs.upgrade_pool(&args).unwrap_err().errno(), Some(Errno::ENOSPC));
    assert_eq!(features_enabled(&changes(&log)), [features()[0].name]);
    assert_eq!(changes(&log).len(), 1);
    let (result, sent) = upgraded(5000, &[], Some("legacy"), false);
    assert!(result.unwrap().is_empty());
    assert_eq!(sent, []);
    let (result, sent) = upgraded(28, &[], Some("legacy"), false);
    assert!(matches!(
        result,
        Err(Error::PoolRefused {
            reason: PoolRefusal::LegacyCompatibility,
            ..
        })
    ));
    assert_eq!(sent, []);
}

#[test]
fn a_feature_that_the_loaded_module_lacks_is_not_enabled_by_an_upgrade() {
    let (mut zfs, log) = Fake::new(pool()).kernel();
    let _module = zfs.support_only("hole_birth");
    let args = UpgradePoolArgs {
        pool: "tank",
        dry_run: false,
    };
    assert_eq!(zfs.upgrade_pool(&args).unwrap().features, ["hole_birth"]);
    assert_eq!(features_enabled(&changes(&log)), ["hole_birth"]);
}

#[test]
fn a_dry_run_upgrade_names_what_an_upgrade_would_do_and_changes_and_logs_nothing() {
    let (result, sent) = upgraded(28, &["async_destroy"], None, true);
    let upgrade = result.unwrap();
    assert!(upgrade.feature_flags);
    let (done, _) = upgraded(28, &["async_destroy"], None, false);
    assert_eq!(upgrade, done.unwrap());
    assert_eq!(sent, []);
    let every: Vec<&str> = features().iter().map(|feature| feature.name).collect();
    let (result, sent) = upgraded(5000, &every, None, true);
    assert!(result.unwrap().is_empty());
    assert_eq!(sent, []);
}

fn numbered(header: &str, open: &str, close: &str) -> Vec<(String, u64)> {
    let mut next = 0;
    enum_body(header, open, close)
        .lines()
        .map(|line| line.split("/*").next().unwrap().trim().trim_end_matches(','))
        .filter(|line| !line.is_empty())
        .map(|entry| {
            let (name, number) = match entry.split_once('=') {
                Some((name, number)) => (name.trim(), number.trim().parse().unwrap()),
                None => (entry, next),
            };
            next = number + 1;
            (name.to_owned(), number)
        })
        .collect()
}

fn define(name: &str) -> u64 {
    let mut value = zfs_define(name).unwrap();
    while value.starts_with("SPA_VERSION_") {
        value = zfs_define(&value).unwrap();
    }
    let digits = value.trim_end_matches("ULL");
    match digits.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).unwrap(),
        None => digits.parse().unwrap(),
    }
}

#[test]
fn the_numbers_sent_for_scans_trims_waits_prefetches_prunes_onlines_and_versions_are_the_zfs_tree_s() {
    let Some(header) = zfs_source("include/sys/fs/zfs.h") else {
        return;
    };
    let ours = |pairs: &[(&str, u64)]| -> Vec<(String, u64)> {
        pairs.iter().map(|&(name, number)| (name.to_owned(), number)).collect()
    };
    let funcs = numbered(&header, "typedef enum pool_scan_func {", "} pool_scan_func_t;");
    assert_eq!(
        funcs[..4],
        ours(&[
            ("POOL_SCAN_NONE", POOL_SCAN_NONE),
            ("POOL_SCAN_SCRUB", POOL_SCAN_SCRUB),
            ("POOL_SCAN_RESILVER", POOL_SCAN_RESILVER),
            ("POOL_SCAN_ERRORSCRUB", POOL_SCAN_ERRORSCRUB),
        ])[..]
    );
    let commands = numbered(&header, "typedef enum pool_scrub_cmd {", "} pool_scrub_cmd_t;");
    assert_eq!(
        commands[..3],
        ours(&[
            ("POOL_SCRUB_NORMAL", POOL_SCRUB_NORMAL),
            ("POOL_SCRUB_PAUSE", POOL_SCRUB_PAUSE),
            ("POOL_SCRUB_FROM_LAST_TXG", POOL_SCRUB_FROM_LAST_TXG),
        ])[..]
    );
    let trims = numbered(&header, "typedef enum pool_trim_func {", "} pool_trim_func_t;");
    assert_eq!(
        trims[..3],
        ours(&[
            ("POOL_TRIM_START", POOL_TRIM_START),
            ("POOL_TRIM_CANCEL", POOL_TRIM_CANCEL),
            ("POOL_TRIM_SUSPEND", POOL_TRIM_SUSPEND),
        ])[..]
    );
    let activities = [
        ("ZPOOL_WAIT_CKPT_DISCARD", WaitActivity::CheckpointDiscard),
        ("ZPOOL_WAIT_FREE", WaitActivity::Free),
        ("ZPOOL_WAIT_INITIALIZE", WaitActivity::Initialize(None)),
        ("ZPOOL_WAIT_REPLACE", WaitActivity::Replace),
        ("ZPOOL_WAIT_REMOVE", WaitActivity::Remove),
        ("ZPOOL_WAIT_RESILVER", WaitActivity::Resilver),
        ("ZPOOL_WAIT_SCRUB", WaitActivity::Scrub),
        ("ZPOOL_WAIT_TRIM", WaitActivity::Trim(None)),
        ("ZPOOL_WAIT_RAIDZ_EXPAND", WaitActivity::RaidzExpand),
    ];
    let waits = numbered(&header, "typedef enum {", "} zpool_wait_activity_t;");
    let ours_waits: Vec<(String, u64)> = activities
        .iter()
        .map(|&(name, activity)| (name.to_owned(), u64::try_from(activity.code().0).unwrap()))
        .collect();
    assert_eq!(waits[..9], ours_waits[..]);
    let prefetch = numbered(&header, "typedef enum {", "} zpool_prefetch_type_t;");
    assert_eq!(
        prefetch[1..],
        ours(&[
            ("ZPOOL_PREFETCH_DDT", u64::try_from(ZPOOL_PREFETCH_DDT).unwrap()),
            ("ZPOOL_PREFETCH_BRT", u64::try_from(ZPOOL_PREFETCH_BRT).unwrap()),
        ])[..]
    );
    let prune = numbered(&header, "typedef enum {", "} zpool_ddt_prune_unit_t;");
    assert_eq!(
        prune[1..],
        ours(&[
            ("ZPOOL_DDT_PRUNE_AGE", u64::try_from(ZPOOL_DDT_PRUNE_AGE).unwrap()),
            (
                "ZPOOL_DDT_PRUNE_PERCENTAGE",
                u64::try_from(ZPOOL_DDT_PRUNE_PERCENTAGE).unwrap()
            ),
        ])[..]
    );
    assert_eq!(define("ZFS_ONLINE_EXPAND"), ZFS_ONLINE_EXPAND);
    for (name, version) in [
        ("SPA_VERSION_INITIAL", SPA_VERSION_INITIAL),
        ("SPA_VERSION_REFRESERVATION", SPA_VERSION_REFRESERVATION),
        ("SPA_VERSION_USERREFS", SPA_VERSION_USERREFS),
        ("SPA_VERSION_HOLES", SPA_VERSION_HOLES),
        ("SPA_VERSION_BEFORE_FEATURES", SPA_VERSION_BEFORE_FEATURES),
        ("SPA_VERSION_FEATURES", SPA_VERSION_FEATURES),
    ] {
        assert_eq!(define(name), version, "{name}");
    }
}
