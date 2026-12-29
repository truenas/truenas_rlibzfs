// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::fchown;

use common::{Scratch, as_root, as_user, live, run};
use truenas_rlibzfs::{Errno, SetUserQuotasArgs, UserQuota, UserQuotaArgs, UserSpaceArgs, ZfsUserQuota};

type Figures = BTreeMap<(String, u32), u64>;

fn cli(subcommand: &str, kind: &str, resource: &str) -> Figures {
    let mut args = vec![subcommand, "-Hp", "-o", "name,used,quota,objused,objquota"];
    if kind != "project" {
        args.extend(["-n", "-t", if kind == "user" { "posixuser" } else { "posixgroup" }]);
    }
    args.push(resource);
    let figures = [
        kind.to_owned(),
        format!("{kind}quota"),
        format!("{kind}obj"),
        format!("{kind}objquota"),
    ];
    let mut out = Figures::new();
    for line in run("zfs", &args).lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let id: u32 = fields[0].parse().unwrap();
        for (figure, value) in figures.iter().zip(&fields[1..]) {
            if let Ok(value) = value.parse::<u64>()
                && value != 0
            {
                out.insert((figure.clone(), id), value);
            }
        }
    }
    out
}

fn figure(quota_type: ZfsUserQuota) -> String {
    let prefix = quota_type.prefix().trim_end_matches('@');
    prefix.strip_suffix("used").unwrap_or(prefix).to_owned()
}

#[test]
fn every_figure_of_user_accounting_and_each_limit_set_match_zfs_userspace() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "accounting", &[]);
    let mut file = std::fs::File::create(scratch.mount_point().join("owned")).unwrap();
    file.write_all(b"owned by another user").unwrap();
    fchown(&file, Some(4242), Some(4343)).unwrap();
    drop(file);
    let quota = |quota_type, xid, value| UserQuota { quota_type, xid, value };
    live.zfs
        .set_user_quotas(&SetUserQuotasArgs {
            resource: &scratch.0,
            quotas: &[
                quota(ZfsUserQuota::UserQuota, 4242, 10 << 20),
                quota(ZfsUserQuota::GroupQuota, 4343, 20 << 20),
                quota(ZfsUserQuota::UserObjQuota, 4242, 100),
                quota(ZfsUserQuota::GroupObjQuota, 5000, 200),
                quota(ZfsUserQuota::ProjectQuota, 7, 30 << 20),
                quota(ZfsUserQuota::ProjectObjQuota, 7, 300),
            ],
        })
        .unwrap();
    live.zfs.sync_pool(&live.pool).unwrap();
    let read_one = |quota_type, xid| {
        let args = UserQuotaArgs {
            resource: &scratch.0,
            quota_type,
            xid,
        };
        live.zfs.user_quota(&args).unwrap()
    };
    let mut ours = Figures::new();
    for quota_type in ZfsUserQuota::ALL {
        assert_eq!(read_one(quota_type, 6000), 0);
        let spaces = live
            .zfs
            .user_space(&UserSpaceArgs {
                resource: &scratch.0,
                quota_type,
            })
            .unwrap();
        for space in spaces {
            let space = space.unwrap();
            assert_eq!(space.domain, "");
            assert_eq!(
                read_one(quota_type, space.xid),
                space.value,
                "{quota_type:?} {}",
                space.xid
            );
            ours.insert((figure(quota_type), space.xid), space.value);
        }
    }
    let mut theirs = cli("userspace", "user", &scratch.0);
    theirs.extend(cli("groupspace", "group", &scratch.0));
    theirs.extend(cli("projectspace", "project", &scratch.0));
    assert_eq!(ours, theirs);
    let set = [
        ("userquota", 4242, 10 << 20),
        ("groupquota", 4343, 20 << 20),
        ("userobjquota", 4242, 100),
        ("groupobjquota", 5000, 200),
        ("projectquota", 7, 30 << 20),
        ("projectobjquota", 7, 300),
        ("userobj", 4242, 1),
        ("groupobj", 4343, 1),
    ];
    for (figure, id, value) in set {
        assert_eq!(ours.get(&(figure.to_owned(), id)), Some(&value), "{figure}@{id}");
    }
    assert!(ours.contains_key(&("user".to_owned(), 4242)));
}

#[test]
fn users_can_read_only_their_own_figures_and_those_of_their_groups() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let id = |flag| run("id", &[flag]).trim().parse::<u32>().unwrap();
    let (uid, gid) = (id("-u"), id("-g"));
    let resource = format!("{}/fs", live.pool);
    for quota_type in ZfsUserQuota::ALL {
        let read = |xid| {
            let args = UserQuotaArgs {
                resource: &resource,
                quota_type,
                xid,
            };
            live.zfs.user_quota(&args).map_err(|e| e.errno())
        };
        let own = match quota_type.prefix() {
            prefix if prefix.starts_with("user") => Some(uid),
            prefix if prefix.starts_with("group") => Some(gid),
            _ => None,
        };
        assert_eq!(own.map_or(Ok(0), read), Ok(0), "{quota_type:?}");
        assert_eq!(read(0), Err(Some(Errno::EPERM)), "{quota_type:?}");
    }
}
