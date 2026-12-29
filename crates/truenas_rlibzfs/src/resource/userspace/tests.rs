// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::NvValue;
use truenas_zfs_ioctl::testing::{enum_body, name, put_nvlist, put_user_accounts, value, zfs_source};
use truenas_zfs_ioctl::{Ioc, UserAccount};

use super::*;
use crate::resource::{DMU_OST_ZFS, DMU_OST_ZVOL};

type Log = Arc<Mutex<Vec<(Ioc, u64, u64, NvList)>>>;

fn account(rid: u32, space: u64) -> UserAccount {
    UserAccount {
        domain: String::new(),
        rid,
        space,
    }
}

fn kernel(
    volume: bool,
    keystatus: Option<u64>,
    batches: impl Fn(usize) -> Result<Vec<UserAccount>, Errno> + Send + Sync + 'static,
    set: Result<NvList, Errno>,
) -> (Zfs, Log) {
    let log = Log::default();
    let seen = Arc::clone(&log);
    let zfs = Zfs::fake_logging(Some("t: "), move |ioc, cmd, src, dst| {
        let sent = if src.is_empty() {
            NvList::new()
        } else {
            NvList::unpack(src).unwrap()
        };
        let calls = {
            let mut log = seen.lock().unwrap();
            log.push((ioc, cmd.zc_objset_type, cmd.zc_cookie, sent));
            log.iter().filter(|(logged, ..)| *logged == ioc).count()
        };
        match ioc {
            Ioc::ObjsetStats => {
                cmd.zc_objset_stats.dds_type = if volume { DMU_OST_ZVOL } else { DMU_OST_ZFS };
                let mut props = NvList::new();
                if let Some(status) = keystatus {
                    let mut entry = NvList::new();
                    entry.push("value", status).unwrap();
                    props.push("keystatus", NvValue::Nvlist(entry)).unwrap();
                }
                put_nvlist(cmd, dst, &props)
            }
            Ioc::UserspaceMany => {
                assert_eq!(name(cmd), "tank/fs");
                put_user_accounts(cmd, dst, &batches(calls)?);
                cmd.zc_cookie = 100 + calls as u64;
                Ok(())
            }
            Ioc::UserspaceOne => {
                assert_eq!((name(cmd).as_str(), value(cmd).as_str()), ("tank/fs", ""));
                let accounts = batches(calls)?;
                let own = accounts.iter().find(|account| u64::from(account.rid) == cmd.zc_guid);
                cmd.zc_cookie = own.map_or(0, |account| account.space);
                Ok(())
            }
            Ioc::SetProp => match &set {
                Ok(errors) => {
                    put_nvlist(cmd, dst, errors)?;
                    if errors.is_empty() { Ok(()) } else { Err(Errno::EPERM) }
                }
                Err(errno) => Err(*errno),
            },
            Ioc::LogHistory => put_nvlist(cmd, dst, &NvList::new()),
            _ => panic!("{ioc:?}"),
        }
    });
    (zfs, log)
}

fn calls(log: &Log, ioc: Ioc) -> Vec<(u64, u64)> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|(logged, ..)| *logged == ioc)
        .map(|&(_, figure, cookie, _)| (figure, cookie))
        .collect()
}

fn logged(log: &Log) -> Vec<String> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|(ioc, ..)| *ioc == Ioc::LogHistory)
        .map(|(.., sent)| sent.lookup::<&str>("message").unwrap().to_owned())
        .collect()
}

fn read(zfs: &Zfs, quota_type: ZfsUserQuota) -> Result<Vec<(u32, u64)>, Error> {
    let spaces = zfs.user_space(&UserSpaceArgs {
        resource: "tank/fs",
        quota_type,
    })?;
    spaces
        .map(|space| space.map(|space| (space.xid, space.value)))
        .collect()
}

fn read_one(zfs: &Zfs, quota_type: ZfsUserQuota, xid: u32) -> Result<u64, Error> {
    zfs.user_quota(&UserQuotaArgs {
        resource: "tank/fs",
        quota_type,
        xid,
    })
}

fn failed_with(err: &Error) -> Option<Errno> {
    match err {
        Error::Ioctl(truenas_zfs_ioctl::Error::Failed { errno, .. }) => Some(*errno),
        _ => None,
    }
}

#[test]
fn user_space_reads_each_batch_from_the_cookie_the_last_gave_until_one_is_empty() {
    let (zfs, log) = kernel(
        false,
        None,
        |n| {
            Ok(match n {
                1 => vec![account(0, 1), account(1000, 2)],
                2 => vec![account(1001, 3)],
                _ => Vec::new(),
            })
        },
        Ok(NvList::new()),
    );
    assert_eq!(
        read(&zfs, ZfsUserQuota::GroupObjQuota).unwrap(),
        [(0, 1), (1000, 2), (1001, 3)]
    );
    assert_eq!(calls(&log, Ioc::UserspaceMany), [(7, 0), (7, 101), (7, 102)]);
}

#[test]
fn one_figure_is_read_by_its_type_and_posix_id_and_tried_again_while_the_filesystem_is_unmounted() {
    let (zfs, log) = kernel(
        false,
        None,
        |n| match n {
            1 | 2 => Err(Errno::EBUSY),
            _ => Ok(vec![account(0, 1), account(1000, 2)]),
        },
        Ok(NvList::new()),
    );
    assert_eq!(read_one(&zfs, ZfsUserQuota::GroupObjQuota, 1000).unwrap(), 2);
    assert_eq!(calls(&log, Ioc::UserspaceOne), [(7, 0); 3]);
}

#[test]
fn one_figure_that_needs_a_feature_the_pool_lacks_is_an_error_rather_than_0() {
    let (zfs, _) = kernel(false, None, |_| Err(Errno::ENOTSUP), Ok(NvList::new()));
    let err = read_one(&zfs, ZfsUserQuota::UserObjUsed, 0).unwrap_err();
    assert_eq!(failed_with(&err), Some(Errno::ENOTSUP));
}

#[test]
fn a_figure_that_needs_a_feature_the_pool_lacks_has_no_entries_but_other_failures_come_from_the_call() {
    let (zfs, _) = kernel(false, None, |_| Err(Errno::ENOTSUP), Ok(NvList::new()));
    for quota_type in ZfsUserQuota::ALL {
        let result = read(&zfs, quota_type);
        match quota_type {
            ZfsUserQuota::UserUsed | ZfsUserQuota::UserQuota | ZfsUserQuota::GroupUsed | ZfsUserQuota::GroupQuota => {
                assert_eq!(
                    failed_with(&result.unwrap_err()),
                    Some(Errno::ENOTSUP),
                    "{quota_type:?}"
                );
            }
            _ => assert_eq!(result.unwrap(), [], "{quota_type:?}"),
        }
    }
    let (zfs, _) = kernel(false, None, |_| Err(Errno::EACCES), Ok(NvList::new()));
    let err = zfs
        .user_space(&UserSpaceArgs {
            resource: "tank/fs",
            quota_type: ZfsUserQuota::UserUsed,
        })
        .unwrap_err();
    assert_eq!(failed_with(&err), Some(Errno::EACCES));
}

#[test]
fn a_batch_refused_while_the_filesystem_is_unmounted_is_tried_again_from_its_cookie_up_to_fifty_times() {
    let (zfs, log) = kernel(
        false,
        None,
        |n| match n {
            1 => Ok(vec![account(5, 6)]),
            2 | 3 => Err(Errno::EBUSY),
            _ => Ok(Vec::new()),
        },
        Ok(NvList::new()),
    );
    assert_eq!(read(&zfs, ZfsUserQuota::UserUsed).unwrap(), [(5, 6)]);
    assert_eq!(calls(&log, Ioc::UserspaceMany), [(0, 0), (0, 101), (0, 101), (0, 101)]);
    let (zfs, log) = kernel(false, None, |_| Err(Errno::EBUSY), Ok(NvList::new()));
    let err = read(&zfs, ZfsUserQuota::UserUsed).unwrap_err();
    assert_eq!(failed_with(&err), Some(Errno::EBUSY));
    assert_eq!(calls(&log, Ioc::UserspaceMany).len(), 50);
}

fn quota(quota_type: ZfsUserQuota, xid: u32, value: u64) -> UserQuota {
    UserQuota { quota_type, xid, value }
}

fn set(zfs: &Zfs, quotas: &[UserQuota]) -> Result<(), Error> {
    zfs.set_user_quotas(&SetUserQuotasArgs {
        resource: "tank/fs",
        quotas,
    })
}

#[test]
fn each_limit_is_sent_by_its_hex_id_with_its_type_id_and_value_the_last_of_a_name_winning() {
    let (zfs, log) = kernel(false, Some(2), |_| Ok(Vec::new()), Ok(NvList::new()));
    set(
        &zfs,
        &[
            quota(ZfsUserQuota::UserQuota, 1000, 1),
            quota(ZfsUserQuota::ProjectObjQuota, 0, 0),
            quota(ZfsUserQuota::UserQuota, 1000, 1 << 30),
        ],
    )
    .unwrap();
    let log = log.lock().unwrap();
    let (.., sent) = log.iter().find(|(ioc, ..)| *ioc == Ioc::SetProp).unwrap();
    let pairs: Vec<(&str, &[u64])> = sent
        .iter()
        .map(|pair| match pair.value() {
            NvValue::Uint64Array(values) => (pair.name_str().unwrap(), &values[..]),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        pairs,
        [
            ("projectobjquota@0-", &[11, 0, 0][..]),
            ("userquota@3e8-", &[1, 1000, 1 << 30][..])
        ]
    );
}

#[test]
fn setting_limits_logs_how_many_were_sent_as_truenas_pylibzfs_logs_it() {
    let (zfs, log) = kernel(false, None, |_| Ok(Vec::new()), Ok(NvList::new()));
    set(
        &zfs,
        &[
            quota(ZfsUserQuota::GroupQuota, 7, 1),
            quota(ZfsUserQuota::GroupQuota, 7, 2),
            quota(ZfsUserQuota::UserObjQuota, 7, 3),
        ],
    )
    .unwrap();
    assert_eq!(logged(&log), ["t: set 2 ZFS userquotas on tank/fs"]);
}

#[test]
fn a_figure_that_is_not_a_limit_or_a_resource_that_is_not_a_filesystem_is_refused_before_anything_is_set() {
    let (zfs, log) = kernel(false, None, |_| Ok(Vec::new()), Ok(NvList::new()));
    let err = set(
        &zfs,
        &[
            quota(ZfsUserQuota::UserQuota, 1, 1),
            quota(ZfsUserQuota::ProjectUsed, 2, 1),
        ],
    )
    .unwrap_err();
    assert!(
        matches!(
            &err,
            Error::PropertyRefused { property, reason: PropertyRefusal::Readonly } if property == "projectused@2"
        ),
        "{err:?}"
    );
    assert!(log.lock().unwrap().is_empty());
    let (zfs, log) = kernel(true, None, |_| Ok(Vec::new()), Ok(NvList::new()));
    let err = set(&zfs, &[quota(ZfsUserQuota::UserQuota, 1, 1)]).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::PropertyRefused { property, reason: PropertyRefusal::NotFor(ZfsType::Volume) }
                if property == "userquota@1"
        ),
        "{err:?}"
    );
    assert_eq!(calls(&log, Ioc::SetProp), []);
}

#[test]
fn a_limit_on_an_encrypted_filesystem_whose_key_is_not_loaded_is_refused_since_it_can_stop_the_kernel() {
    let (zfs, log) = kernel(false, Some(1), |_| Ok(Vec::new()), Ok(NvList::new()));
    let err = set(&zfs, &[quota(ZfsUserQuota::UserQuota, 1, 1)]).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::ResourceRefused { resource, reason: ResourceRefusal::KeyNotLoaded } if resource == "tank/fs"
        ),
        "{err:?}"
    );
    assert_eq!(calls(&log, Ioc::SetProp), []);
    let (zfs, log) = kernel(false, Some(2), |_| Ok(Vec::new()), Ok(NvList::new()));
    set(&zfs, &[quota(ZfsUserQuota::UserQuota, 1, 1)]).unwrap();
    assert_eq!(calls(&log, Ioc::SetProp).len(), 1);
}

#[test]
fn a_limit_the_kernel_did_not_set_is_named_as_zfs_get_shows_it() {
    let mut errors = NvList::new();
    errors.push("projectquota@ffffffff-", Errno::EINVAL.0).unwrap();
    let (zfs, log) = kernel(false, None, |_| Ok(Vec::new()), Ok(errors));
    let err = set(
        &zfs,
        &[
            quota(ZfsUserQuota::UserQuota, 1, 1),
            quota(ZfsUserQuota::ProjectQuota, u32::MAX, 1),
        ],
    )
    .unwrap_err();
    match err {
        Error::Ioctl(truenas_zfs_ioctl::Error::ItemsFailed { failed, .. }) => {
            assert_eq!(failed, [("projectquota@4294967295".to_owned(), Errno::EINVAL)]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(logged(&log), Vec::<String>::new());
}

#[test]
fn an_empty_list_of_limits_sends_nothing() {
    let (zfs, log) = kernel(true, None, |_| Ok(Vec::new()), Ok(NvList::new()));
    set(&zfs, &[]).unwrap();
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn each_figure_has_the_number_and_prefix_the_zfs_tree_gives_it() {
    let Some(header) = zfs_source("include/sys/fs/zfs.h") else {
        return;
    };
    let body = enum_body(&header, "typedef enum {", "} zfs_userquota_prop_t;");
    let names: Vec<String> = body
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "ZFS_NUM_USERQUOTA_PROPS")
        .map(|name| name.trim_start_matches("ZFS_PROP_").to_lowercase())
        .collect();
    let prefixes: Vec<String> = ZfsUserQuota::ALL
        .iter()
        .enumerate()
        .map(|(number, quota_type)| {
            assert_eq!(*quota_type as usize, number);
            quota_type.prefix().trim_end_matches('@').to_owned()
        })
        .collect();
    assert_eq!(prefixes, names);
}
