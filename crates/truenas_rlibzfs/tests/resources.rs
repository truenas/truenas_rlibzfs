// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

use std::collections::BTreeSet;

use truenas_rlibzfs::{
    Resource, ResourceArgs, ResourceMask, SnapshotOrder, SnapshotsArgs, Value, WalkResourcesArgs, ZfsProp, ZfsPropSet,
    ZfsType, check_pool_name, check_resource_name,
};

mod common;

use common::{Live, assert_tables, cli_table, literal, live, ours, pylibzfs, run};

fn args(name: &str, props: ZfsPropSet, want: ResourceMask) -> ResourceArgs<'_> {
    ResourceArgs {
        name,
        props,
        want,
        ..ResourceArgs::default()
    }
}

fn everything(live: &Live) -> Vec<Resource> {
    walk(live, ZfsPropSet::ALL, ResourceMask::USER_PROPS)
}

fn walk(live: &Live, props: ZfsPropSet, want: ResourceMask) -> Vec<Resource> {
    live.zfs
        .walk_resources(&WalkResourcesArgs {
            root: &live.pool,
            props,
            want,
            snapshots: true,
            ..WalkResourcesArgs::default()
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[test]
fn every_property_zfs_get_all_shows_matches_it() {
    let Some(live) = live() else { return };
    let cli = cli_table(&[
        "get",
        "-Hp",
        "-r",
        "-t",
        "filesystem,volume,snapshot",
        "all",
        &live.pool,
    ]);
    let resources = everything(&live);
    assert_tables(&ours(&resources, |_| true, true), &cli);
}

#[test]
fn a_walk_reaches_what_zfs_list_lists_once_each() {
    let Some(live) = live() else { return };
    let listed: BTreeSet<String> = run("zfs", &["list", "-H", "-o", "name", "-r", "-t", "all", &live.pool])
        .lines()
        .filter(|name| !name.contains('#'))
        .map(str::to_owned)
        .collect();
    let walked: Vec<String> = walk(&live, ZfsPropSet::EMPTY, ResourceMask::empty())
        .iter()
        .map(|resource| resource.name().to_owned())
        .collect();
    assert_eq!(walked.iter().cloned().collect::<BTreeSet<_>>(), listed);
    assert_eq!(walked.len(), listed.len());
    for (i, name) in walked.iter().enumerate() {
        let parent = name.rsplit_once(['/', '@']).map(|(parent, _)| parent);
        if let Some(parent) = parent {
            let at = walked.iter().position(|n| n == parent).unwrap();
            assert!(at < i, "{parent} after {name}");
        }
    }
}

#[test]
fn received_props_are_what_zfs_get_reports_as_received() {
    let Some(live) = live() else { return };
    let name = format!("{}/recv2", live.pool);
    let resource = live
        .zfs
        .resource(&args(&name, ZfsPropSet::EMPTY, ResourceMask::RECEIVED))
        .unwrap();
    assert!(resource.mask().contains(ResourceMask::RECEIVED));
    let received = resource.received().unwrap();
    for line in run("zfs", &["get", "-Hp", "-o", "property,received", "all", &name]).lines() {
        let (prop, value) = line.split_once('\t').unwrap();
        let ours = match ZfsProp::from_name(prop) {
            Some(prop) => received.get(prop).map(|p| literal(prop, p)),
            None => received.user().get(prop).map(|p| p.value.as_str().unwrap().to_owned()),
        };
        assert_eq!(ours.as_deref().unwrap_or("-"), value, "{prop}");
    }
    assert_eq!(received.number(ZfsProp::Quota), Some(64 << 20));
    let fs = live
        .zfs
        .resource(&args(
            &format!("{}/fs", live.pool),
            ZfsPropSet::EMPTY,
            ResourceMask::RECEIVED,
        ))
        .unwrap();
    assert!(fs.received().is_none() && !fs.mask().contains(ResourceMask::RECEIVED));
}

#[test]
fn a_set_brings_only_those_of_its_members_that_apply_to_the_kind() {
    let Some(live) = live() else { return };
    let set = ZfsPropSet::of(&[
        ZfsProp::Compression,
        ZfsProp::Volsize,
        ZfsProp::Mounted,
        ZfsProp::Version,
    ]);
    let members = |name: String| -> Vec<ZfsProp> {
        let resource = live.zfs.resource(&args(&name, set, ResourceMask::empty())).unwrap();
        assert_eq!(resource.mask(), ResourceMask::empty(), "{name}");
        assert!(resource.props().user().is_empty(), "{name}");
        resource.props().iter().map(|(prop, _)| prop).collect()
    };
    let pool = &live.pool;
    assert_eq!(members(format!("{pool}/vol")), [ZfsProp::Volsize, ZfsProp::Compression]);
    assert_eq!(
        members(format!("{pool}/fs")),
        [ZfsProp::Mounted, ZfsProp::Compression, ZfsProp::Version]
    );
    assert_eq!(members(format!("{pool}/fs@first")), [ZfsProp::Version]);
}

#[test]
fn user_properties_come_only_when_asked_and_a_bare_read_has_no_properties() {
    let Some(live) = live() else { return };
    let fs = format!("{}/fs", live.pool);
    let user = live
        .zfs
        .resource(&args(&fs, ZfsPropSet::EMPTY, ResourceMask::all()))
        .unwrap();
    assert_eq!(user.mask(), ResourceMask::USER_PROPS | ResourceMask::MOUNT_POINT);
    assert_eq!(user.props().iter().count(), 0);
    assert_eq!(user.props().user()["user:sent"].value, Value::String("yes".to_owned()));
    let bare = live
        .zfs
        .resource(&args(&fs, ZfsPropSet::EMPTY, ResourceMask::empty()))
        .unwrap();
    assert_eq!(bare.mask(), ResourceMask::empty());
    assert_eq!(bare.props().iter().count() + bare.props().user().len(), 0);
    let guid = live
        .zfs
        .resource(&args(&fs, ZfsProp::Guid.into(), ResourceMask::empty()))
        .unwrap();
    assert_eq!(guid.props().number(ZfsProp::Guid), Some(bare.stats().guid));
}

#[test]
fn a_missing_filesystem_snapshot_or_pool_in_a_name_is_not_found_and_a_bookmark_name_is_refused() {
    let Some(live) = live() else { return };
    let pool = &live.pool;
    for name in [
        pool.clone(),
        format!("{pool}/fs"),
        format!("{pool}/vol"),
        format!("{pool}/fs@first"),
    ] {
        assert!(live.zfs.resource_exists(&name).unwrap(), "{name}");
    }
    for name in [
        format!("{pool}/fs/gone"),
        format!("{pool}/gone/child"),
        format!("{pool}/fs@gone"),
        format!("{pool}-gone/fs"),
    ] {
        assert!(!live.zfs.resource_exists(&name).unwrap(), "{name}");
    }
    let bookmark = live.zfs.resource_exists(&format!("{pool}/space#b1")).unwrap_err();
    assert!(
        matches!(
            &bookmark,
            truenas_rlibzfs::Error::ResourceRefused {
                reason: truenas_rlibzfs::ResourceRefusal::BadName(_),
                ..
            }
        ),
        "{bookmark:?}"
    );
}

#[test]
fn snapshots_asked_for_by_createtxg_come_as_zfs_list_s_createtxg_lists_them() {
    let Some(live) = live() else { return };
    let order = format!("{}/order", live.pool);
    let listed = run(
        "zfs",
        &[
            "list",
            "-H",
            "-o",
            "name",
            "-s",
            "createtxg",
            "-t",
            "snapshot",
            "-d",
            "1",
            &order,
        ],
    );
    let ours: Vec<String> = live
        .zfs
        .snapshots(&SnapshotsArgs {
            resource: &order,
            order: SnapshotOrder::CreateTxg,
            ..SnapshotsArgs::default()
        })
        .unwrap()
        .map(|snapshot| snapshot.unwrap().name().to_owned())
        .collect();
    assert_eq!(ours, listed.lines().collect::<Vec<_>>());
}

const NAME_IS_VALID: &str = r#"
import sys, truenas_pylibzfs as z
for arg in sys.argv[1:]:
    kind, name = arg.split("\t", 1)
    print(int(z.name_is_valid(name=name, type=z.ZFSType["ZFS_TYPE_" + kind])))
"#;

#[test]
fn each_name_gets_the_verdict_of_truenas_pylibzfs_name_is_valid() {
    let long = "x".repeat(300);
    let names = [
        "tank",
        "tank/fs",
        "tank/fs ",
        "tank /fs",
        "tank/%recv",
        "tank/fs@snap",
        "tank/fs@snap ",
        "tank/fs#mark",
        "tank//fs",
        "/tank",
        "tank/",
        "tank/fs@",
        "tank/a@b@c",
        "tank/a@b#c",
        "tank/.",
        "tank/..",
        "tank/fs$",
        "tank:x.y_z-1",
        "mirror",
        "mirrors",
        "raidz2",
        "draid1",
        "log",
        "logs",
        "spare",
        "spares",
        "1tank",
        "c0t0d0",
        "",
        long.as_str(),
    ];
    let kinds = [
        ("FILESYSTEM", Some(ZfsType::Filesystem)),
        ("VOLUME", Some(ZfsType::Volume)),
        ("SNAPSHOT", Some(ZfsType::Snapshot)),
        ("BOOKMARK", Some(ZfsType::Bookmark)),
        ("POOL", None),
    ];
    let mut args = Vec::new();
    let mut ours = Vec::new();
    for (word, kind) in kinds {
        for name in names {
            args.push(format!("{word}\t{name}"));
            let verdict = match kind {
                Some(kind) => check_resource_name(name, kind),
                None => check_pool_name(name),
            };
            ours.push(verdict);
        }
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(out) = pylibzfs(NAME_IS_VALID, &args, &[]) else {
        return;
    };
    let theirs: Vec<&str> = out.lines().collect();
    assert_eq!(theirs.len(), args.len());
    for ((arg, ours), theirs) in args.iter().zip(&ours).zip(theirs) {
        assert_eq!(ours.is_ok(), theirs == "1", "{arg:?}: {ours:?}");
    }
}
