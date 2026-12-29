// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::process::Command;

use common::json::Json;
use common::{as_root, as_user, fixture_pools, live, run, source};
use truenas_rlibzfs::{Errno, Error, PoolHistoryArgs, Value, VdevProp, VdevPropertiesArgs};

fn lines(program: &str, args: &[&str]) -> Vec<Vec<String>> {
    run(program, args)
        .lines()
        .map(|line| line.split('\t').map(str::to_owned).collect())
        .collect()
}

fn names(args: &[&str]) -> Vec<String> {
    run("zfs", args).lines().map(str::to_owned).collect()
}

#[test]
fn every_hold_matches_zfs_holds() {
    let Some(live) = live() else { return };
    let snapshots = names(&["list", "-H", "-t", "snapshot", "-o", "name", "-r", &live.pool]);
    let mut theirs: BTreeMap<&str, BTreeMap<String, u64>> =
        snapshots.iter().map(|s| (s.as_str(), BTreeMap::new())).collect();
    let mut args = vec!["holds", "-Hp"];
    args.extend(snapshots.iter().map(String::as_str));
    let out = lines("zfs", &args);
    for line in &out {
        theirs
            .get_mut(line[0].as_str())
            .unwrap()
            .insert(line[1].clone(), line[2].parse().unwrap());
    }
    for snapshot in &snapshots {
        assert_eq!(
            live.zfs.snapshot_holds(snapshot).unwrap(),
            theirs[snapshot.as_str()],
            "{snapshot}"
        );
    }
    assert!(
        theirs.values().any(|holds| holds.len() == 2),
        "no snapshot of the fixture has two holds"
    );
}

#[test]
fn every_bookmark_matches_zfs_list_and_its_own_lookup() {
    let Some(live) = live() else { return };
    let fields = "name,guid,createtxg,creation,referenced,logicalreferenced,redact_snaps,ivsetguid";
    let theirs: BTreeMap<String, Vec<String>> = lines(
        "zfs",
        &["list", "-Hp", "-t", "bookmark", "-o", fields, "-r", &live.pool],
    )
    .into_iter()
    .map(|line| (line[0].clone(), line[1..].to_vec()))
    .collect();
    let ratios: BTreeMap<String, String> = lines(
        "zfs",
        &[
            "list",
            "-Hp",
            "-t",
            "snapshot",
            "-o",
            "guid,refcompressratio",
            "-r",
            &live.pool,
        ],
    )
    .into_iter()
    .map(|line| (line[0].clone(), line[1].clone()))
    .collect();
    let mut seen = Vec::new();
    for resource in names(&["list", "-H", "-t", "filesystem,volume", "-o", "name", "-r", &live.pool]) {
        for bookmark in live.zfs.bookmarks(&resource).unwrap() {
            let number = |n: Option<u64>| n.map_or("-".to_owned(), |n| n.to_string());
            let redact = match &bookmark.redact_snaps {
                None => "-".to_owned(),
                Some(guids) if guids.is_empty() => "none".to_owned(),
                Some(guids) => guids.iter().map(u64::to_string).collect::<Vec<_>>().join(","),
            };
            let ours = [
                bookmark.guid.to_string(),
                bookmark.createtxg.to_string(),
                bookmark.creation.to_string(),
                number(bookmark.referenced),
                number(bookmark.logical_referenced),
                redact,
                bookmark.ivset_guid.to_string(),
            ];
            assert_eq!(ours[..], theirs[&bookmark.name][..], "{}", bookmark.name);
            let ratio = bookmark.compress_ratio.unwrap();
            assert_eq!(
                format!("{}.{:02}", ratio / 100, ratio % 100),
                ratios[&bookmark.guid.to_string()],
                "{}",
                bookmark.name
            );
            assert_eq!(bookmark.redact_complete, bookmark.redact_snaps.as_ref().map(|_| true));
            let mut single = live.zfs.bookmark(&bookmark.name).unwrap();
            assert_eq!((&single.redact_snaps, single.redact_complete), (&None, None));
            single.redact_snaps.clone_from(&bookmark.redact_snaps);
            single.redact_complete = bookmark.redact_complete;
            assert_eq!(single, bookmark);
            seen.push(bookmark);
        }
    }
    assert_eq!(seen.len(), theirs.len());
    assert!(
        seen.iter().any(|b| b.redact_snaps.is_some()),
        "the fixture has no redaction bookmark"
    );
}

#[test]
fn written_matches_zfs_get_for_every_older_snapshot_and_bookmark_and_fails_where_it_shows_none() {
    let Some(live) = live() else { return };
    let resource = format!("{}/space", live.pool);
    let marks = ["@s1", "@s2", "@s3", "#b1", "#b3", "#copy"];
    let props: Vec<String> = marks.iter().map(|m| format!("written{m}")).collect();
    let (mut found, mut failed) = (0, 0);
    for target in [
        resource.clone(),
        format!("{resource}@s1"),
        format!("{resource}@s2"),
        format!("{resource}@s3"),
    ] {
        let theirs = names(&["get", "-Hp", "-o", "value", &props.join(","), &target]);
        for (mark, value) in marks.iter().zip(&theirs) {
            let since = format!("{resource}{mark}");
            let ours = match live.zfs.space_written_since(&target, &since) {
                Ok(space) => {
                    found += 1;
                    space.used.to_string()
                }
                Err(Error::Ioctl { .. }) => {
                    failed += 1;
                    "-".to_owned()
                }
                Err(e) => panic!("{target} since {since}: {e}"),
            };
            assert_eq!(&ours, value, "{target} since {since}");
        }
    }
    assert!(found > 0 && failed > 0, "{found} found and {failed} failed");
}

#[test]
fn the_space_destroying_snapshots_frees_matches_zfs_destroy() {
    let Some(live) = live() else { return };
    let snapshot = |s: &str| format!("{}/space@{s}", live.pool);
    for (first, last) in [
        ("s1", "s1"),
        ("s1", "s2"),
        ("s1", "s3"),
        ("s2", "s2"),
        ("s2", "s3"),
        ("s3", "s3"),
    ] {
        let range = format!("{}%{last}", snapshot(first));
        let theirs = lines("zfs", &["destroy", "-nvp", &range])
            .into_iter()
            .find(|line| line[0] == "reclaim")
            .unwrap();
        let ours = live
            .zfs
            .space_freed_by_destroying(&snapshot(first), &snapshot(last))
            .unwrap();
        assert_eq!(ours.used.to_string(), theirs[1], "{range}");
    }
}

type Printed = BTreeMap<String, (String, String)>;

fn vdev_literal(prop: VdevProp, value: &Value) -> Option<String> {
    use VdevProp::*;
    Some(match (prop, value) {
        (Expandsz, Value::Number(0)) => "-".to_owned(),
        (ChecksumN | ChecksumT | IoN | IoT | SlowIoN | SlowIoT | Fragmentation, Value::Number(u64::MAX)) => {
            "-".to_owned()
        }
        (Fragmentation, Value::Number(n)) => format!("{n}%"),
        (_, Value::Number(n)) => n.to_string(),
        (_, Value::Index(_, name)) => (*name)?.to_owned(),
        (_, Value::String(s)) => s.clone(),
        (_, other) => panic!("{prop} has the value {other:?}"),
    })
}

fn zpool_get_vdevs(pool: &str) -> Vec<(String, Printed)> {
    let out = Command::new("zpool")
        .args(["get", "-Hp", "all", pool, "all-vdevs"])
        .output()
        .unwrap();
    let mut vdevs: Vec<(String, Printed)> = Vec::new();
    for line in String::from_utf8(out.stdout).unwrap().lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if vdevs.last().is_none_or(|(name, _)| name != f[0]) {
            vdevs.push((f[0].to_owned(), BTreeMap::new()));
        }
        let props = &mut vdevs.last_mut().unwrap().1;
        props.insert(f[1].to_owned(), (f[2].to_owned(), f[3].to_owned()));
    }
    assert!(!vdevs.is_empty(), "{pool}: {}", String::from_utf8_lossy(&out.stderr));
    vdevs
}

fn between(ours: &str, before: &str, after: &str) -> bool {
    if ours == before || ours == after {
        return true;
    }
    match (ours.parse::<u64>(), before.parse::<u64>(), after.parse::<u64>()) {
        (Ok(n), Ok(a), Ok(b)) => a.min(b) <= n && n <= a.max(b),
        _ => false,
    }
}

#[test]
fn every_vdev_property_matches_zpool_get() {
    let Some(live) = live() else { return };
    let mut local = Vec::new();
    for pool in fixture_pools(&live) {
        let before = zpool_get_vdevs(&pool);
        let ours: Vec<_> = before
            .iter()
            .map(|(_, theirs)| {
                let guid = theirs["guid"].0.parse().unwrap();
                live.zfs
                    .vdev_properties(&VdevPropertiesArgs { pool: &pool, guid })
                    .unwrap()
            })
            .collect();
        let after = zpool_get_vdevs(&pool);
        assert_eq!(before.len(), after.len(), "{pool}");
        for (((vdev, theirs), (_, later)), ours) in before.iter().zip(&after).zip(&ours) {
            for (name, (value, src)) in theirs {
                let got = if name.contains(':') {
                    ours.user()
                        .get(name)
                        .map(|p| (p.value.as_str().unwrap().to_owned(), source(&p.source)))
                } else {
                    let prop = VdevProp::from_name(name).unwrap_or_else(|| panic!("{pool} {vdev}: unknown {name}"));
                    ours.get(prop)
                        .and_then(|p| Some((vdev_literal(prop, &p.value)?, source(&p.source))))
                };
                let missing = if name == "trim_support" {
                    ("-", "-")
                } else {
                    ("-", "default")
                };
                match got {
                    Some((v, s)) => {
                        assert_eq!(&s, src, "{pool} {vdev} {name}");
                        let (later, _) = &later[name];
                        assert!(
                            between(&v, value, later),
                            "{pool} {vdev} {name}: {v} is not {value} or {later}"
                        );
                    }
                    None => assert_eq!((value.as_str(), src.as_str()), missing, "{pool} {vdev} {name}"),
                }
                if src == "local" {
                    local.push(name.clone());
                }
            }
            for (prop, p) in ours.iter() {
                if vdev_literal(prop, &p.value).is_some() {
                    assert!(
                        theirs.contains_key(prop.name()),
                        "{pool} {vdev}: zpool get lacks {prop}"
                    );
                }
            }
            for name in ours.user().keys() {
                assert!(theirs.contains_key(name), "{pool} {vdev}: zpool get lacks {name}");
            }
        }
    }
    for name in ["comment", "checksum_n", "io_n", "failfast", "user:where", "user:role"] {
        assert!(local.iter().any(|n| n == name), "the fixture sets no {name} on a vdev");
    }
}

#[test]
fn every_error_log_entry_reads_as_zpool_status_names_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let mut kinds = [false; 3];
    for pool in fixture_pools(&live) {
        let json = Json::parse(&run("zpool", &["status", "-vj", "--json-int", &pool]));
        let mut theirs: Vec<String> = match json.get("pools").unwrap().get(&pool).unwrap().get("errlist") {
            Some(Json::Array(paths)) => paths.iter().map(Json::text).collect(),
            _ => Vec::new(),
        };
        let mut ours: Vec<String> = live
            .zfs
            .error_log(&pool)
            .unwrap()
            .into_iter()
            .map(|entry| live.zfs.error_entry_path(&pool, entry).unwrap().into_string().unwrap())
            .collect();
        ours.sort();
        theirs.sort();
        assert_eq!(ours, theirs, "{pool}");
        for path in &ours {
            kinds[0] |= path.starts_with('/');
            kinds[1] |= path.contains(":/") && !path.contains('@');
            kinds[2] |= path.contains("@keep:/");
        }
    }
    assert_eq!(
        kinds, [true; 3],
        "the fixture lacks a mounted, an unmounted or a snapshot's file with errors"
    );
}

#[test]
fn reads_that_need_root_are_refused_to_other_users_with_the_errno_of_their_policy() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let errors = format!("{}-errors", live.pool);
    let refused = |result: Result<(), Error>, errno| assert_eq!(result.err().and_then(|e| e.errno()), Some(errno));
    refused(
        live.zfs
            .pool_history(&PoolHistoryArgs {
                pool: &live.pool,
                ..PoolHistoryArgs::default()
            })
            .unwrap()
            .next()
            .unwrap()
            .map(drop),
        Errno::EPERM,
    );
    refused(live.zfs.error_log(&errors).map(drop), Errno::EACCES);
    refused(live.zfs.resource_name_by_id(&errors, 54).map(drop), Errno::EPERM);
    refused(live.zfs.object_path(&errors, 2).map(drop), Errno::EPERM);
    refused(live.zfs.events().unwrap().next().unwrap().map(drop), Errno::EPERM);
}
