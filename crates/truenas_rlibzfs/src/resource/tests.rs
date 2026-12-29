// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::testing::{ZfsCmd, name, put_nvlist, set_name};

use truenas_ros::mount::MountAttr;

use super::*;
use crate::pool::altroot::Altroot;
use crate::snapshot::model::prop_entry;
use crate::{ChildResourcesArgs, RootFilesystemsArgs, SnapshotOrder, SnapshotsArgs, Source, Value, WalkResourcesArgs};
use std::path::PathBuf;

pub(crate) struct Scratch(pub(crate) PathBuf);

impl Scratch {
    pub(crate) fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rlibzfs-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn named_refusal(result: Result<impl std::fmt::Debug, Error>) -> (String, ResourceRefusal) {
    match result {
        Err(Error::ResourceRefused { resource, reason }) => (resource, reason),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_resource_is_looked_up_without_its_properties_and_only_enoent_means_it_is_missing() {
    let zfs = Zfs::fake(|ioc, cmd, _, _| {
        assert_eq!(ioc, Ioc::ObjsetStats);
        assert!(
            cmd.zc_simple != 0 || cmd.zc_nvlist_dst == 0,
            "the kernel would read every property"
        );
        match name(cmd).as_str() {
            "tank/fs" | "tank/fs@snap" => Ok(()),
            "tank/gone" => Err(Errno::ENOENT),
            _ => Err(Errno::EINVAL),
        }
    });
    assert!(zfs.resource_exists("tank/fs").unwrap());
    assert!(zfs.resource_exists("tank/fs@snap").unwrap());
    assert!(!zfs.resource_exists("tank/gone").unwrap());
    for name in ["tank/fs#mark", "tank//fs", ""] {
        let refused = zfs.resource_exists(name).unwrap_err();
        assert!(
            matches!(
                &refused,
                Error::ResourceRefused {
                    reason: ResourceRefusal::BadName(_),
                    ..
                }
            ),
            "{name}: {refused:?}"
        );
    }
    let suspended = Zfs::fake(|_, _, _, _| Err(Errno::EAGAIN));
    assert_eq!(
        suspended.resource_exists("tank/fs").unwrap_err().errno(),
        Some(Errno::EAGAIN)
    );
}

#[test]
fn a_name_no_filesystem_volume_or_snapshot_can_have_is_refused_before_the_kernel_is_asked() {
    let zfs = Zfs::fake(|ioc, cmd, _, _| match name(cmd).as_str() {
        "tank/fs/%recv" => Err(Errno::ENOENT),
        name => panic!("{ioc} was sent for {name:?}"),
    });
    let read = |name| {
        zfs.resource(&ResourceArgs {
            name,
            ..ResourceArgs::default()
        })
        .unwrap_err()
    };
    for (name, why) in [
        ("tank/fs#mark", NameError::UnexpectedBookmarkDelimiter),
        ("tank//fs", NameError::EmptyComponent),
    ] {
        let e = read(name);
        assert!(
            matches!(&e, Error::ResourceRefused { resource, reason: ResourceRefusal::BadName(got) }
                if resource == name && *got == why),
            "{name}: {e:?}"
        );
    }
    assert_eq!(read("tank/fs/%recv").errno(), Some(Errno::ENOENT));
}

#[test]
fn a_resource_names_the_pool_it_is_in() {
    let zfs = Zfs::fake(|_, cmd, _, _| {
        cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
        Ok(())
    });
    let resource = zfs
        .resource(&ResourceArgs {
            name: "tank/a/b@s",
            ..ResourceArgs::default()
        })
        .unwrap();
    assert_eq!(resource.pool_name(), "tank");
}

#[test]
fn each_pool_s_root_is_listed_but_one_gone_by_its_turn_and_another_error_does_not_end_the_list() {
    let zfs = Zfs::fake(|ioc, cmd, _, dst| match (ioc, name(cmd).as_str()) {
        (Ioc::PoolConfigs, _) => {
            let mut configs = NvList::new();
            for pool in ["a", "b", "c", "d"] {
                configs.push(pool, NvList::new()).unwrap();
            }
            cmd.zc_cookie = 1;
            put_nvlist(cmd, dst, &configs)
        }
        (Ioc::ObjsetStats, "b") => Err(Errno::ENOENT),
        (Ioc::ObjsetStats, "c") => Err(Errno::EIO),
        (Ioc::ObjsetStats, _) => {
            cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
            Ok(())
        }
        _ => panic!("unexpected {ioc}"),
    });
    let got: Vec<Result<String, Option<Errno>>> = zfs
        .root_filesystems(&RootFilesystemsArgs::default())
        .unwrap()
        .map(|root| root.map(|r| r.name().to_owned()).map_err(|e| e.errno()))
        .collect();
    assert_eq!(got, [Ok("a".to_owned()), Err(Some(Errno::EIO)), Ok("d".to_owned())]);
}

fn kernel_lists(log: Arc<Mutex<Vec<(Ioc, u8)>>>) -> Zfs {
    Zfs::fake(move |ioc, cmd, _, dst| {
        log.lock().unwrap().push((ioc, cmd.zc_simple));
        let mut list = NvList::new();
        match ioc {
            Ioc::ObjsetStats => {
                cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
                cmd.zc_objset_stats.dds_guid = 7;
                if cmd.zc_simple != 0 {
                    return Ok(());
                }
                list.push("compression", prop_entry(1u64, Some("tank/fs"))).unwrap();
                let yes = std::ffi::CString::new("yes").unwrap();
                list.push("user:sent", prop_entry(yes, Some("tank/fs"))).unwrap();
                put_nvlist(cmd, dst, &list)
            }
            Ioc::ObjsetZplprops => {
                list.push("version", 5u64).unwrap();
                put_nvlist(cmd, dst, &list)
            }
            Ioc::ObjsetRecvdProps => put_nvlist(cmd, dst, &list),
            _ => panic!("unexpected {ioc}"),
        }
    })
}

#[test]
fn a_read_sends_only_the_ioctls_its_set_needs_and_answers_only_with_its_members() {
    const FULL: u8 = 0;
    const SIMPLE: u8 = 1;
    let cases = [
        (
            ZfsPropSet::EMPTY,
            ResourceMask::empty(),
            vec![(Ioc::ObjsetStats, SIMPLE)],
            vec![],
        ),
        (
            ZfsPropSet::of(&[ZfsProp::Guid, ZfsProp::Type]),
            ResourceMask::empty(),
            vec![(Ioc::ObjsetStats, SIMPLE)],
            vec![ZfsProp::Type, ZfsProp::Guid],
        ),
        (
            ZfsProp::Compression.into(),
            ResourceMask::empty(),
            vec![(Ioc::ObjsetStats, FULL)],
            vec![ZfsProp::Compression],
        ),
        (
            ZfsProp::Version.into(),
            ResourceMask::empty(),
            vec![(Ioc::ObjsetStats, SIMPLE), (Ioc::ObjsetZplprops, SIMPLE)],
            vec![ZfsProp::Version],
        ),
        (
            ZfsPropSet::EMPTY,
            ResourceMask::USER_PROPS,
            vec![(Ioc::ObjsetStats, FULL)],
            vec![],
        ),
        (
            ZfsPropSet::EMPTY,
            ResourceMask::RECEIVED,
            vec![(Ioc::ObjsetStats, SIMPLE), (Ioc::ObjsetRecvdProps, SIMPLE)],
            vec![],
        ),
    ];
    for (props, want, ioctls, members) in cases {
        let log = Arc::new(Mutex::new(Vec::new()));
        let zfs = kernel_lists(log.clone());
        let args = ResourceArgs {
            name: "tank/fs",
            props,
            want,
            ..ResourceArgs::default()
        };
        let resource = zfs.resource(&args).unwrap();
        let sent: Vec<(Ioc, u8)> = log
            .lock()
            .unwrap()
            .iter()
            .map(|&(ioc, simple)| (ioc, if ioc == Ioc::ObjsetStats { simple } else { SIMPLE }))
            .collect();
        assert_eq!(sent, ioctls, "{props:?} {want:?}");
        let got: Vec<ZfsProp> = resource.props().iter().map(|(prop, _)| prop).collect();
        assert_eq!(got, members, "{props:?} {want:?}");
        let user = want.contains(ResourceMask::USER_PROPS);
        assert_eq!(!resource.props().user().is_empty(), user, "{props:?} {want:?}");
        assert_eq!(resource.mask().contains(ResourceMask::USER_PROPS), user);
    }
}

fn kernel_with_children() -> Zfs {
    Zfs::fake(|ioc, cmd, _, dst| {
        let children: &[&str] = match (ioc, name(cmd).as_str()) {
            (Ioc::ObjsetStats, _) => &[],
            (Ioc::DatasetListNext, "tank") => &["tank/a", "tank/b"],
            (Ioc::SnapshotListNext, "tank/a") => &["tank/a@snap"],
            (Ioc::DatasetListNext | Ioc::SnapshotListNext, _) => return Err(Errno::ESRCH),
            _ => panic!("unexpected {ioc}"),
        };
        if ioc != Ioc::ObjsetStats {
            let Some(child) = children.get(cmd.zc_cookie as usize) else {
                return Err(Errno::ESRCH);
            };
            set_name(cmd, child);
            cmd.zc_cookie += 1;
        }
        cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
        cmd.zc_objset_stats.dds_is_snapshot = u8::from(name(cmd).contains('@'));
        if cmd.zc_simple != 0 {
            return Ok(());
        }
        put_nvlist(cmd, dst, &NvList::new())
    })
}

fn kernel_with_snapshots(snapshots: &'static [(&'static str, u64)]) -> Zfs {
    Zfs::fake(move |ioc, cmd, _, _| {
        assert_eq!(ioc, Ioc::SnapshotListNext);
        let Some(&(snapshot, txg)) = snapshots.get(cmd.zc_cookie as usize) else {
            return Err(Errno::ESRCH);
        };
        if snapshot.is_empty() {
            return Err(Errno::EIO);
        }
        set_name(cmd, snapshot);
        cmd.zc_cookie += 1;
        cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
        cmd.zc_objset_stats.dds_is_snapshot = 1;
        cmd.zc_objset_stats.dds_creation_txg = txg;
        Ok(())
    })
}

#[test]
fn snapshots_come_oldest_first_only_when_asked_with_one_name_each_and_never_in_part_before_an_error() {
    let names = |zfs: &Zfs, order| -> Vec<Result<String, Option<Errno>>> {
        let args = SnapshotsArgs {
            resource: "tank/fs",
            order,
            ..SnapshotsArgs::default()
        };
        zfs.snapshots(&args)
            .unwrap()
            .map(|item| item.map(|snapshot| snapshot.name().to_owned()).map_err(|e| e.errno()))
            .collect()
    };
    let ok = |names: &[&str]| -> Vec<Result<String, Option<Errno>>> {
        names.iter().map(|name| Ok((*name).to_owned())).collect()
    };
    let renamed = kernel_with_snapshots(&[
        ("tank/fs@c", 30),
        ("tank/fs@old", 20),
        ("tank/fs@a", 10),
        ("tank/fs@new", 20),
    ]);
    assert_eq!(
        names(&renamed, SnapshotOrder::Unsorted),
        ok(&["tank/fs@c", "tank/fs@old", "tank/fs@a", "tank/fs@new"])
    );
    assert_eq!(
        names(&renamed, SnapshotOrder::CreateTxg),
        ok(&["tank/fs@a", "tank/fs@new", "tank/fs@c"])
    );
    let failing = kernel_with_snapshots(&[("tank/fs@b", 2), ("", 0)]);
    let mut part = ok(&["tank/fs@b"]);
    part.push(Err(Some(Errno::EIO)));
    assert_eq!(names(&failing, SnapshotOrder::Unsorted), part);
    assert_eq!(names(&failing, SnapshotOrder::CreateTxg), [Err(Some(Errno::EIO))]);
}

fn mount_children(mounts: &mut mounts::fake::FakeMounts) {
    for (superblock, name) in [(1, "tank"), (2, "tank/a"), (3, "tank/b")] {
        mounts.name(superblock, name);
    }
    mounts.mount(10, None, MountAttr::empty());
    mounts.mount(11, Some(1), MountAttr::empty());
    mounts.mount(12, None, MountAttr::empty());
    mounts.mount(13, Some(2), MountAttr::RDONLY);
    mounts.mount(14, None, MountAttr::empty());
    mounts.mount(15, Some(3), MountAttr::empty());
    mounts.mount(16, None, MountAttr::empty());
}

#[test]
fn a_list_beneath_a_resource_that_does_not_exist_ends_with_enoent_and_an_empty_one_beneath_one_that_does_not() {
    let zfs = Zfs::fake(|ioc, cmd, _, _| match (ioc, name(cmd).as_str()) {
        (Ioc::DatasetListNext | Ioc::SnapshotListNext, _) => Err(Errno::ESRCH),
        (Ioc::ObjsetStats, "tank/gone") => Err(Errno::ENOENT),
        (Ioc::ObjsetStats, _) => {
            cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
            Ok(())
        }
        _ => panic!("unexpected {ioc}"),
    });
    let children = |parent| -> Vec<Option<Errno>> {
        let args = ChildResourcesArgs {
            parent,
            ..ChildResourcesArgs::default()
        };
        zfs.child_resources(&args)
            .unwrap()
            .map(|item| item.unwrap_err().errno())
            .collect()
    };
    let snapshots = |resource| -> Vec<Option<Errno>> {
        let args = SnapshotsArgs {
            resource,
            ..SnapshotsArgs::default()
        };
        zfs.snapshots(&args)
            .unwrap()
            .map(|item| item.unwrap_err().errno())
            .collect()
    };
    assert_eq!(children("tank/gone"), [Some(Errno::ENOENT)]);
    assert_eq!(snapshots("tank/gone"), [Some(Errno::ENOENT)]);
    assert_eq!(children("tank/empty"), []);
    assert_eq!(snapshots("tank/empty"), []);
}

#[test]
fn the_mount_point_asked_for_is_where_the_first_mount_is_and_none_where_there_is_no_mount() {
    let mounts = mounts::fake::install();
    mount_children(&mut mounts.get());
    let zfs = kernel_with_children();
    let walk = |want| {
        let args = WalkResourcesArgs {
            root: "tank",
            want,
            snapshots: true,
            ..WalkResourcesArgs::default()
        };
        zfs.walk_resources(&args)
            .unwrap()
            .map(|resource| {
                let resource = resource.unwrap();
                let point = resource.mount_point().map(|point| point.display().to_string());
                (resource.name().to_owned(), point, resource.mask())
            })
            .collect::<Vec<_>>()
    };
    let got = ResourceMask::MOUNT_POINT;
    let at = |point: &str| Some(point.to_owned());
    assert_eq!(
        walk(ResourceMask::MOUNT_POINT),
        [
            ("tank".to_owned(), at("/mnt/11"), got),
            ("tank/a".to_owned(), at("/mnt/13"), got),
            ("tank/a@snap".to_owned(), None, got),
            ("tank/b".to_owned(), at("/mnt/15"), got),
        ]
    );
    assert!(
        walk(ResourceMask::empty())
            .iter()
            .all(|(_, point, mask)| point.is_none() && mask.is_empty())
    );
    let volume = Zfs::fake(|_, cmd, _, _| {
        cmd.zc_objset_stats.dds_type = DMU_OST_ZVOL;
        Ok(())
    });
    let read = volume
        .resource(&ResourceArgs {
            name: "tank/vol",
            want: ResourceMask::MOUNT_POINT,
            ..ResourceArgs::default()
        })
        .unwrap();
    assert_eq!((read.mount_point(), read.mask()), (None, ResourceMask::empty()));
}

#[test]
fn the_mount_table_is_listed_once_for_each_call_or_walk_that_needs_it() {
    let mounts = mounts::fake::install();
    mount_children(&mut mounts.get());
    let lists = |read: &dyn Fn(&Zfs)| {
        let zfs = kernel_with_children();
        mounts.get().calls();
        read(&zfs);
        mounts.get().calls().0
    };
    let walk = |zfs: &Zfs, props: ZfsPropSet| {
        let args = WalkResourcesArgs {
            root: "tank",
            props,
            snapshots: true,
            ..WalkResourcesArgs::default()
        };
        let found: Vec<String> = zfs
            .walk_resources(&args)
            .unwrap()
            .map(|resource| resource.unwrap().name().to_owned())
            .collect();
        assert_eq!(found, ["tank", "tank/a", "tank/a@snap", "tank/b"]);
    };
    let options = ZfsPropSet::of(&[ZfsProp::Readonly, ZfsProp::Xattr, ZfsProp::Devices]);
    assert_eq!(lists(&|zfs| walk(zfs, ZfsProp::Mounted.into())), 1);
    assert_eq!(lists(&|zfs| walk(zfs, options)), 1);
    assert_eq!(lists(&|zfs| walk(zfs, ZfsProp::Compression.into())), 0);
    let children = |zfs: &Zfs| {
        let args = ChildResourcesArgs {
            parent: "tank",
            props: options,
            ..ChildResourcesArgs::default()
        };
        assert_eq!(zfs.child_resources(&args).unwrap().map(Result::unwrap).count(), 2);
    };
    assert_eq!(lists(&children), 1);
    let snapshots = |zfs: &Zfs| {
        let args = SnapshotsArgs {
            resource: "tank/a",
            props: options,
            ..SnapshotsArgs::default()
        };
        assert_eq!(zfs.snapshots(&args).unwrap().map(Result::unwrap).count(), 1);
    };
    assert_eq!(lists(&snapshots), 1);
    let twice = |zfs: &Zfs| {
        for name in ["tank/a", "tank/b"] {
            let args = ResourceArgs {
                name,
                props: options,
                ..ResourceArgs::default()
            };
            zfs.resource(&args).unwrap();
        }
    };
    assert_eq!(lists(&twice), 2);
}

fn readonly(zfs: &Zfs, name: &str) -> Source {
    let args = ResourceArgs {
        name,
        props: ZfsProp::Readonly.into(),
        ..ResourceArgs::default()
    };
    zfs.resource(&args)
        .unwrap()
        .props()
        .get(ZfsProp::Readonly)
        .unwrap()
        .source
        .clone()
}

#[test]
fn a_mounted_filesystem_read_again_costs_one_listmount_and_one_statmount() {
    let mounts = mounts::fake::install();
    mount_children(&mut mounts.get());
    let zfs = kernel_with_children();
    assert_eq!(readonly(&zfs, "tank/b"), Source::Default);
    for (name, source) in [
        ("tank/b", Source::Default),
        ("tank/a", Source::Temporary),
        ("tank", Source::Default),
    ] {
        mounts.get().calls();
        assert_eq!(readonly(&zfs, name), source, "{name}");
        assert_eq!(mounts.get().calls(), (1, 1), "{name}");
    }
}

#[test]
fn a_read_made_during_a_walk_reads_the_mount_table_itself_rather_than_wait_for_it() {
    let mounts = mounts::fake::install();
    mount_children(&mut mounts.get());
    let zfs = kernel_with_children();
    let args = WalkResourcesArgs {
        root: "tank",
        props: ZfsProp::Readonly.into(),
        ..WalkResourcesArgs::default()
    };
    let mut walked = 0;
    for resource in zfs.walk_resources(&args).unwrap() {
        resource.unwrap();
        assert_eq!(readonly(&zfs, "tank/a"), Source::Temporary);
        walked += 1;
    }
    assert_eq!(walked, 3);
}

#[test]
fn an_inconsistent_objset_is_being_received_unless_libzfs_knows_its_kind_and_the_test_only_kind_is_not_one() {
    const DMU_OST_META: u32 = 1;
    const DMU_OST_OTHER: u32 = 4;
    let stats = |objset_type| ObjsetStats {
        guid: 0,
        creation_txg: 0,
        objset_type,
        is_snapshot: false,
        inconsistent: true,
        redacted: false,
        num_clones: 0,
        origin: None,
        encrypted: None,
    };
    assert!(untyped_receive(&stats(ObjsetType::Other(DMU_OST_META))));
    assert!(!untyped_receive(&stats(ObjsetType::Other(DMU_OST_OTHER))));
}

#[test]
fn a_resource_a_receive_has_not_yet_given_a_kind_is_busy_to_a_read_and_left_out_of_lists() {
    const DMU_OST_NONE: u32 = 0;
    let names = ["tank/a", "tank/raw", "tank/b"];
    let zfs = Zfs::fake(move |ioc, cmd, _, _| {
        let receiving = |cmd: &mut ZfsCmd| {
            cmd.zc_objset_stats.dds_type = DMU_OST_NONE;
            cmd.zc_objset_stats.dds_inconsistent = 1;
        };
        match ioc {
            Ioc::ObjsetStats if name(cmd) == "tank/raw" => receiving(cmd),
            Ioc::ObjsetStats if name(cmd) == "tank/odd" => cmd.zc_objset_stats.dds_type = DMU_OST_NONE,
            Ioc::ObjsetStats => cmd.zc_objset_stats.dds_type = DMU_OST_ZFS,
            Ioc::DatasetListNext if name(cmd).starts_with("tank/") => return Err(Errno::ESRCH),
            Ioc::DatasetListNext => {
                let Some(child) = names.get(cmd.zc_cookie as usize) else {
                    return Err(Errno::ESRCH);
                };
                set_name(cmd, child);
                cmd.zc_cookie += 1;
                cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
                if *child == "tank/raw" {
                    receiving(cmd);
                }
            }
            Ioc::SnapshotListNext => return Err(Errno::ESRCH),
            _ => panic!("unexpected {ioc}"),
        }
        Ok(())
    });
    let read = zfs.resource(&ResourceArgs {
        name: "tank/raw",
        ..ResourceArgs::default()
    });
    let busy = read.unwrap_err();
    assert!(
        matches!(&busy, Error::BeingReceived(name) if name == "tank/raw"),
        "{busy:?}"
    );
    assert_eq!(busy.errno(), Some(Errno::EBUSY));
    let odd = zfs.resource(&ResourceArgs {
        name: "tank/odd",
        ..ResourceArgs::default()
    });
    assert!(matches!(odd, Err(Error::BadReply { .. })), "{odd:?}");
    let children: Vec<String> = zfs
        .child_resources(&ChildResourcesArgs {
            parent: "tank",
            ..ChildResourcesArgs::default()
        })
        .unwrap()
        .map(|resource| resource.unwrap().name().to_owned())
        .collect();
    assert_eq!(children, ["tank/a", "tank/b"]);
    let walked: Vec<String> = zfs
        .walk_resources(&WalkResourcesArgs {
            root: "tank",
            snapshots: true,
            ..WalkResourcesArgs::default()
        })
        .unwrap()
        .map(|resource| resource.unwrap().name().to_owned())
        .collect();
    assert_eq!(walked, ["tank", "tank/a", "tank/b"]);
}

#[test]
fn a_received_mountpoint_carries_the_altroot_as_zfs_get_shows_it_and_read_only_values_are_left_out() {
    let zfs = Zfs::fake(|ioc, cmd, _, dst| {
        let entry = |value: NvValue| prop_entry(value, Some("$recvd"));
        let text = |s: &str| NvValue::String(std::ffi::CString::new(s).unwrap());
        match ioc {
            Ioc::ObjsetStats => {
                cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::ObjsetRecvdProps => {
                let mut list = NvList::new();
                list.push("mountpoint", entry(text("/data"))).unwrap();
                list.push("used", entry(NvValue::Uint64(5))).unwrap();
                list.push("compression", entry(NvValue::Uint64(1))).unwrap();
                put_nvlist(cmd, dst, &list)
            }
            Ioc::PoolConfigs => {
                cmd.zc_cookie = 1;
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::PoolGetProps => {
                let mut altroot = NvList::new();
                altroot.push_string("value", "/srv").unwrap();
                let mut props = NvList::new();
                props.push("altroot", altroot).unwrap();
                put_nvlist(cmd, dst, &props)
            }
            _ => panic!("unexpected {ioc}"),
        }
    });
    let read = |altroot| {
        zfs.resource(&ResourceArgs {
            name: "tank/data/child",
            want: ResourceMask::RECEIVED,
            altroot,
            ..ResourceArgs::default()
        })
        .unwrap()
    };
    let resource = read(Altroot::Known(Some("/mnt")));
    let received = resource.received().unwrap();
    assert_eq!(received.string(ZfsProp::Mountpoint), Some("/mnt/data"));
    assert_eq!(received.get(ZfsProp::Mountpoint).unwrap().source, Source::Received);
    assert_eq!(received.number(ZfsProp::Compression), Some(1));
    assert_eq!(received.get(ZfsProp::Used), None);
    let resource = read(Altroot::Known(None));
    assert_eq!(resource.received().unwrap().string(ZfsProp::Mountpoint), Some("/data"));
    let resource = read(Altroot::Cached);
    assert_eq!(
        resource.received().unwrap().string(ZfsProp::Mountpoint),
        Some("/srv/data")
    );
}

fn kernel_with_clones(clones: u64, listed: bool, log: Arc<Mutex<Vec<(Ioc, String)>>>) -> Zfs {
    Zfs::fake(move |ioc, cmd, _, dst| {
        log.lock().unwrap().push((ioc, name(cmd)));
        let children: &[&str] = match (ioc, name(cmd).as_str()) {
            (Ioc::ObjsetStats, _) => &[],
            (Ioc::DatasetListNext, "tank") => &["tank/a", "tank/b", "tank/v"],
            (Ioc::DatasetListNext, "tank/b") => &["tank/b/c"],
            (Ioc::DatasetListNext, _) => return Err(Errno::ESRCH),
            _ => panic!("unexpected {ioc}"),
        };
        if ioc != Ioc::ObjsetStats {
            let Some(child) = children.get(cmd.zc_cookie as usize) else {
                return Err(Errno::ESRCH);
            };
            set_name(cmd, child);
            cmd.zc_cookie += 1;
        }
        let resource = name(cmd);
        let stats = &mut cmd.zc_objset_stats;
        stats.dds_type = if resource == "tank/v" { 3 } else { DMU_OST_ZFS };
        stats.dds_is_snapshot = u8::from(resource.contains('@'));
        if matches!(resource.as_str(), "tank/a" | "tank/b/c") {
            stats.dds_origin[..9].copy_from_slice(b"tank@snap");
        }
        if resource == "tank@snap" {
            stats.dds_num_clones = clones;
        }
        if cmd.zc_simple != 0 {
            return Ok(());
        }
        let mut props = NvList::new();
        if listed && resource == "tank@snap" {
            let mut names = NvList::new();
            names.push("tank/b/c", NvValue::Boolean).unwrap();
            let mut entry = NvList::new();
            entry.push("value", NvValue::Nvlist(names)).unwrap();
            props.push("clones", NvValue::Nvlist(entry)).unwrap();
        }
        put_nvlist(cmd, dst, &props)
    })
}

#[test]
fn a_snapshot_s_clones_the_kernel_leaves_out_are_found_in_its_pool_as_libzfs_finds_them() {
    let read = |clones, listed, props| {
        let log = Arc::default();
        let zfs = kernel_with_clones(clones, listed, Arc::clone(&log));
        let resource = zfs
            .resource(&ResourceArgs {
                name: "tank@snap",
                props,
                ..Default::default()
            })
            .unwrap();
        let walked = log.lock().unwrap().iter().any(|(_, name)| name != "tank@snap");
        (
            resource.props().get(ZfsProp::Clones).map(|prop| prop.value.clone()),
            walked,
        )
    };
    let clones = ZfsPropSet::of(&[ZfsProp::Clones]);
    let names = |names: &[&str]| Some(Value::Names(names.iter().map(|name| (*name).to_owned()).collect()));
    assert_eq!(read(2, false, clones), (names(&["tank/a", "tank/b/c"]), true));
    assert_eq!(read(3, false, clones), (None, true));
    assert_eq!(read(1, true, clones), (names(&["tank/b/c"]), false));
    assert_eq!(read(0, false, clones), (None, false));
    let used = ZfsPropSet::of(&[ZfsProp::Used]);
    assert_eq!(read(2, false, used), (None, false));
}
