// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use super::*;
use crate::Errno;
use crate::testing::{assert_fits_kernel_table, fake, list_of, name, put_nvlist, recording, zfs_define};

#[test]
fn each_pool_action_sends_its_values_under_the_names_and_types_of_its_kernel_table_and_every_key_it_requires() {
    let (dev, sent) = recording(|ioc, cmd, dst| {
        let mut out = NvList::new();
        if ioc == Ioc::Wait {
            out.push(WAIT_WAITED, NvValue::BooleanValue(true)).unwrap();
        }
        put_nvlist(cmd, dst, &out)
    });
    let scrub = |func, command, date_start, date_end| PoolScrubArgs {
        pool: "tank",
        func,
        command,
        date_start,
        date_end,
    };
    dev.pool_scrub(&scrub(1, 0, Some(10), Some(20))).unwrap();
    dev.pool_scrub(&scrub(3, 1, None, Some(20))).unwrap();
    dev.pool_scrub(&scrub(0, 2, Some(10), None)).unwrap();
    assert!(
        dev.wait(&WaitArgs {
            pool: "tank",
            activity: 2,
            tag: Some(77),
        })
        .unwrap()
    );
    dev.wait(&WaitArgs {
        pool: "tank",
        activity: 6,
        tag: None,
    })
    .unwrap();
    dev.pool_sync(&PoolSyncArgs {
        pool: "tank",
        force: true,
    })
    .unwrap();
    dev.pool_sync(&PoolSyncArgs {
        pool: "tank",
        force: false,
    })
    .unwrap();
    dev.pool_prefetch("tank", 2).unwrap();
    dev.pool_trim(&PoolTrimArgs {
        pool: "tank",
        command: 2,
        vdevs: &[("/dev/sda1", 11), ("/dev/sdb1", 12)],
        rate: 1 << 20,
        secure: true,
    })
    .unwrap();
    dev.ddt_prune(&DdtPruneArgs {
        pool: "tank",
        unit: 1,
        amount: 86_400,
    })
    .unwrap();
    let u = NvValue::Uint64;
    let expected = [
        (
            Ioc::PoolScrub,
            list_of(&[
                (SCAN_TYPE, u(1)),
                (SCAN_COMMAND, u(0)),
                (SCAN_DATE_START, u(10)),
                (SCAN_DATE_END, u(20)),
            ]),
        ),
        (
            Ioc::PoolScrub,
            list_of(&[(SCAN_TYPE, u(3)), (SCAN_COMMAND, u(1)), (SCAN_DATE_END, u(20))]),
        ),
        (
            Ioc::PoolScrub,
            list_of(&[(SCAN_TYPE, u(0)), (SCAN_COMMAND, u(2)), (SCAN_DATE_START, u(10))]),
        ),
        (
            Ioc::Wait,
            list_of(&[(WAIT_ACTIVITY, NvValue::Int32(2)), (WAIT_TAG, u(77))]),
        ),
        (Ioc::Wait, list_of(&[(WAIT_ACTIVITY, NvValue::Int32(6))])),
        (Ioc::PoolSync, list_of(&[(SYNC_FORCE, NvValue::BooleanValue(true))])),
        (Ioc::PoolSync, list_of(&[(SYNC_FORCE, NvValue::BooleanValue(false))])),
        (Ioc::PoolPrefetch, list_of(&[(PREFETCH_TYPE, NvValue::Int32(2))])),
        (
            Ioc::PoolTrim,
            list_of(&[
                (TRIM_COMMAND, u(2)),
                (
                    TRIM_VDEVS,
                    list_of(&[("/dev/sda1", u(11)), ("/dev/sdb1", u(12))]).into(),
                ),
                (TRIM_RATE, u(1 << 20)),
                (TRIM_SECURE, NvValue::BooleanValue(true)),
            ]),
        ),
        (
            Ioc::DdtPrune,
            list_of(&[(DDT_PRUNE_UNIT, NvValue::Int32(1)), (DDT_PRUNE_AMOUNT, u(86_400))]),
        ),
    ];
    let sent = sent.lock().unwrap();
    let ours: Vec<(Ioc, NvList)> = sent.iter().map(|(ioc, _, list)| (*ioc, list.clone())).collect();
    assert_eq!(ours, expected);
    assert!(sent.iter().all(|(_, pool, _)| pool == "tank"));
    for (ioc, list) in &ours {
        assert_fits_kernel_table(*ioc, list);
    }
}

#[test]
fn the_vdevs_that_a_trim_failed_for_are_read_from_the_list_inside_the_reply() {
    let trim = |errno: Errno, reply: NvList, name| {
        let dev = fake(move |_, cmd, _, dst| {
            put_nvlist(cmd, dst, &reply)?;
            Err(errno)
        });
        dev.pool_trim(&PoolTrimArgs {
            pool: "tank",
            vdevs: &[(name, 11), ("/b", 12)],
            ..PoolTrimArgs::default()
        })
        .unwrap_err()
    };
    let failed = list_of(&[("11", NvValue::Int64(16)), ("12", NvValue::Int64(95))]);
    let err = trim(Errno::EINVAL, list_of(&[(TRIM_VDEVS, failed.into())]), "/a");
    let Error::ItemsFailed {
        errno, failed, more, ..
    } = &err
    else {
        panic!("{err:?}");
    };
    assert_eq!((*errno, *more), (Errno::EINVAL, 0));
    let expected = [("11".to_owned(), Errno::EBUSY), ("12".to_owned(), Errno::ENOTSUP)];
    assert_eq!(*failed, expected);
    let whole = trim(Errno::EROFS, NvList::new(), "/a");
    assert!(
        matches!(
            whole,
            Error::Failed {
                errno: Errno::EROFS,
                ..
            }
        ),
        "{whole:?}"
    );
    let cut = trim(Errno::EINVAL, NvList::new(), "/a\0b");
    assert!(matches!(&cut, Error::BadName(name) if name == "/a\0b"), "{cut:?}");
}

#[test]
fn the_reply_of_a_wait_is_read_under_the_name_the_zfs_tree_defines() {
    if let Some(name) = zfs_define("ZPOOL_WAIT_WAITED") {
        assert_eq!(WAIT_WAITED, name);
    }
}

#[test]
fn a_wait_whose_reply_lacks_wait_waited_is_a_bad_reply_not_a_wait_that_did_not_wait() {
    let dev = fake(|_, cmd, _, dst| put_nvlist(cmd, dst, &NvList::new()));
    let err = dev
        .wait(&WaitArgs {
            pool: "tank",
            activity: 6,
            tag: None,
        })
        .unwrap_err();
    assert!(matches!(err, Error::BadReply { ioc: Ioc::Wait, .. }), "{err:?}");
}

#[test]
fn an_upgrade_and_a_clear_put_their_arguments_where_their_kernel_handlers_read_them() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, _, _| {
        seen.lock().unwrap().push((
            ioc,
            name(cmd),
            cmd.zc_cookie,
            cmd.zc_guid,
            cmd.zc_nvlist_src,
            cmd.zc_nvlist_dst,
        ));
        Ok(())
    });
    dev.pool_upgrade("tank", 5000).unwrap();
    dev.clear("tank", 0).unwrap();
    dev.clear("tank", 0xfeed).unwrap();
    let tank = || "tank".to_owned();
    assert_eq!(
        *sent.lock().unwrap(),
        [
            (Ioc::PoolUpgrade, tank(), 5000, 0, 0, 0),
            (Ioc::Clear, tank(), 1, 0, 0, 0),
            (Ioc::Clear, tank(), 1, 0xfeed, 0, 0),
        ]
    );
}
