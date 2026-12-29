// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::testing::{flags, name, put_nvlist};

use super::*;
use crate::pool::vdevs::{Parity, PoolRefusal, VdevClass, VdevRefusal, VdevSpec};

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sent {
    pub(crate) ioc: Option<Ioc>,
    pub(crate) guid: u64,
    pub(crate) cookie: u64,
    pub(crate) obj: u64,
    pub(crate) simple: u8,
    pub(crate) flags: u32,
    pub(crate) list: Option<NvList>,
    pub(crate) history: Option<String>,
}

pub(crate) type Log = Arc<Mutex<Vec<Sent>>>;

#[derive(Clone)]
pub(crate) struct Fake {
    pub(crate) config: NvList,
    pub(crate) props: NvList,
    pub(crate) fail: Option<(Ioc, Errno)>,
    pub(crate) online_state: u64,
}

impl Fake {
    pub(crate) fn new(config: NvList) -> Self {
        Self {
            config,
            props: NvList::new(),
            fail: None,
            online_state: 7,
        }
    }

    pub(crate) fn prop(mut self, prop: &str, value: impl Into<NvValue>) -> Self {
        let mut entry = NvList::new();
        entry.push("value", value).unwrap();
        entry.push("source", 8u64).unwrap();
        self.props.push(prop, entry).unwrap();
        self
    }

    pub(crate) fn failing(mut self, ioc: Ioc, errno: Errno) -> Self {
        self.fail = Some((ioc, errno));
        self
    }

    pub(crate) fn kernel(self) -> (Zfs, Log) {
        let log = Log::default();
        let seen = Arc::clone(&log);
        let zfs = Zfs::fake_logging(Some("p: "), move |ioc, cmd, src, dst| {
            if ioc == Ioc::PoolConfigs {
                let mut configs = NvList::new();
                configs.push("tank", NvList::new()).unwrap();
                cmd.zc_cookie = 1;
                return put_nvlist(cmd, dst, &configs);
            }
            let list = (!src.is_empty()).then(|| NvList::unpack(src).unwrap());
            let mut sent = Sent {
                ioc: Some(ioc),
                guid: cmd.zc_guid,
                cookie: cmd.zc_cookie,
                obj: cmd.zc_obj,
                simple: cmd.zc_simple,
                flags: flags(cmd),
                ..Sent::default()
            };
            if ioc == Ioc::LogHistory {
                let message = list.as_ref().unwrap().lookup::<&str>("message").unwrap();
                sent.history = Some(message.to_owned());
            } else {
                sent.list = list;
            }
            seen.lock().unwrap().push(sent);
            if let Some((failing, errno)) = self.fail
                && failing == ioc
            {
                return Err(errno);
            }
            if name(cmd) != "tank" && ioc != Ioc::LogHistory {
                return Err(Errno::ENOENT);
            }
            match ioc {
                Ioc::PoolStats => {
                    cmd.zc_cookie = 0;
                    put_nvlist(cmd, dst, &self.config)
                }
                Ioc::PoolGetProps => put_nvlist(cmd, dst, &self.props),
                Ioc::VdevSetState => {
                    cmd.zc_cookie = self.online_state;
                    Ok(())
                }
                Ioc::Wait => {
                    let mut waited = NvList::new();
                    waited.push("wait_waited", true).unwrap();
                    put_nvlist(cmd, dst, &waited)
                }
                Ioc::LogHistory
                | Ioc::PoolScrub
                | Ioc::PoolTrim
                | Ioc::PoolSync
                | Ioc::PoolPrefetch
                | Ioc::DdtPrune => put_nvlist(cmd, dst, &NvList::new()),
                _ => Ok(()),
            }
        });
        (zfs, log)
    }
}

pub(crate) fn changes(log: &Log) -> Vec<Sent> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|sent| !matches!(sent.ioc, Some(Ioc::PoolStats | Ioc::PoolGetProps)))
        .cloned()
        .collect()
}

pub(crate) fn reads(log: &Log, ioc: Ioc) -> usize {
    log.lock().unwrap().iter().filter(|sent| sent.ioc == Some(ioc)).count()
}

pub(crate) fn history(line: &str) -> Sent {
    Sent {
        ioc: Some(Ioc::LogHistory),
        history: Some(format!("p: {line}")),
        ..Sent::default()
    }
}

pub(crate) fn vdev(kind: &str, id: u64, guid: u64, more: &[(&str, u64)], children: Vec<NvList>) -> NvList {
    let mut vdev = NvList::new();
    vdev.push_string("type", kind).unwrap();
    vdev.push("id", id).unwrap();
    vdev.push("guid", guid).unwrap();
    for (name, value) in more {
        vdev.push(name, *value).unwrap();
    }
    if !children.is_empty() {
        vdev.push("children", children).unwrap();
    }
    vdev
}

pub(crate) fn file(id: u64, guid: u64, path: &str) -> NvList {
    let mut leaf = vdev("file", id, guid, &[], Vec::new());
    leaf.push_string("path", path).unwrap();
    leaf
}

pub(crate) fn files(first_guid: u64, count: u64) -> Vec<NvList> {
    (0..count)
        .map(|at| file(at, first_guid + at, &format!("/f{}", first_guid + at)))
        .collect()
}

pub(crate) fn pool_of(version: u64, tops: Vec<NvList>) -> NvList {
    let mut root = vdev("root", 0, 100, &[], tops);
    root.push("spares", vec![file(0, 31, "/spare")]).unwrap();
    root.push("l2cache", vec![file(0, 41, "/cache")]).unwrap();
    let mut config = NvList::new();
    config.push_string("name", "tank").unwrap();
    config.push("pool_guid", 100u64).unwrap();
    config.push("state", 0u64).unwrap();
    config.push("version", version).unwrap();
    config.push("vdev_tree", root).unwrap();
    config
}

pub(crate) fn pool_at(version: u64) -> NvList {
    let mut log = file(1, 21, "/log");
    log.push("is_log", 1u64).unwrap();
    pool_of(version, vec![vdev("mirror", 0, 1, &[], files(11, 2)), log])
}

pub(crate) fn pool() -> NvList {
    pool_at(5000)
}

fn leaves(list: &NvList) -> Vec<NvList> {
    let Some(NvValue::NvlistArray(children)) = list.get("children") else {
        panic!("no children in {list:?}");
    };
    children.clone()
}

fn leaf(kind: &str, path: &str, ashift: Option<u64>) -> NvList {
    let mut leaf = NvList::new();
    leaf.push_string("type", kind).unwrap();
    leaf.push_string("path", path).unwrap();
    if kind == "disk" {
        leaf.push("whole_disk", 0u64).unwrap();
    }
    if let Some(ashift) = ashift {
        leaf.push("ashift", ashift).unwrap();
    }
    leaf
}

fn mirror_of(paths: &[&'static str]) -> VdevSpec<'static> {
    VdevSpec::Mirror(paths.iter().map(|&path| Device::File(path)).collect())
}

fn storage(spec: VdevSpec<'static>) -> PoolVdevs<'static> {
    PoolVdevs {
        storage: vec![spec],
        ..PoolVdevs::default()
    }
}

fn add(pool: NvList, vdevs: PoolVdevs<'static>, force: bool) -> Result<Vec<Sent>, Error> {
    let (zfs, log) = Fake::new(pool).kernel();
    zfs.add_vdevs(&AddVdevsArgs {
        pool: "tank",
        vdevs,
        force,
        dry_run: false,
    })?;
    Ok(changes(&log))
}

fn vdev_refusal(result: Result<impl fmt::Debug, Error>) -> (VdevClass, usize, VdevRefusal) {
    match result {
        Err(Error::PoolRefused {
            reason: PoolRefusal::Vdev { class, index, reason },
            ..
        }) => (class, index, reason),
        other => panic!("{other:?}"),
    }
}

pub(crate) fn device_refusal(result: Result<impl fmt::Debug, Error>) -> DeviceRefusal {
    match result {
        Err(Error::DeviceRefused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn new_leaves_take_the_pool_s_ashift_only_where_it_is_set_and_the_kernel_checks_sector_sizes_unless_forced() {
    let vdevs = || storage(mirror_of(&["/a", "/b"]));
    for (ashift, force, line) in [(Some(12), false, "zpool add tank"), (None, true, "zpool add -f tank")] {
        let mut fake = Fake::new(pool());
        if let Some(ashift) = ashift {
            fake = fake.prop("ashift", ashift);
        }
        let (zfs, log) = fake.kernel();
        zfs.add_vdevs(&AddVdevsArgs {
            pool: "tank",
            vdevs: vdevs(),
            force,
            dry_run: false,
        })
        .unwrap();
        let sent = changes(&log);
        assert_eq!(sent.len(), 2, "{sent:?}");
        assert_eq!(sent[0].ioc, Some(Ioc::VdevAdd));
        assert_eq!(sent[0].flags, u32::from(!force));
        let tops = leaves(sent[0].list.as_ref().unwrap());
        assert_eq!(
            leaves(&tops[0]),
            [leaf("file", "/a", ashift), leaf("file", "/b", ashift)]
        );
        assert_eq!(sent[1], history(line));
    }
    let mut default = NvList::new();
    default.push("value", 12u64).unwrap();
    default.push("source", 2u64).unwrap();
    let mut fake = Fake::new(pool());
    fake.props.push("ashift", default).unwrap();
    let (zfs, log) = fake.kernel();
    zfs.add_vdevs(&AddVdevsArgs {
        pool: "tank",
        vdevs: vdevs(),
        force: false,
        dry_run: false,
    })
    .unwrap();
    let tops = leaves(changes(&log)[0].list.as_ref().unwrap());
    assert_eq!(leaves(&tops[0])[0], leaf("file", "/a", None));
}

#[test]
fn added_vdevs_are_held_to_the_pool_s_first_storage_vdev_past_its_logs_classes_holes_and_indirect_vdevs() {
    let mut log = file(1, 21, "/log");
    log.push("is_log", 1u64).unwrap();
    let mut special = vdev("mirror", 2, 3, &[], files(51, 2));
    special.push_string("alloc_bias", "special").unwrap();
    let tops = vec![
        vdev("indirect", 0, 2, &[], Vec::new()),
        log,
        special,
        vdev("hole", 3, 4, &[("is_hole", 1)], Vec::new()),
        vdev("raidz", 4, 5, &[("nparity", 1)], files(61, 3)),
    ];
    let pool = || pool_of(5000, tops.clone());
    let raidz = |parity, paths: &[&'static str]| VdevSpec::RaidZ {
        parity,
        devices: paths.iter().map(|&path| Device::File(path)).collect(),
    };
    add(pool(), storage(raidz(Parity::Single, &["/a", "/b", "/c"])), false).unwrap();
    let refused = [
        (storage(mirror_of(&["/a", "/b"])), VdevRefusal::NotLikePool),
        (
            storage(raidz(Parity::Double, &["/a", "/b", "/c"])),
            VdevRefusal::NotLikePool,
        ),
        (
            storage(raidz(Parity::Single, &["/a", "/b", "/c", "/d"])),
            VdevRefusal::NotAsWideAsPool,
        ),
    ];
    for (vdevs, reason) in refused {
        assert_eq!(vdev_refusal(add(pool(), vdevs, false)), (VdevClass::Storage, 0, reason));
    }
    let lone = PoolVdevs {
        special: vec![VdevSpec::Device(Device::File("/s"))],
        ..PoolVdevs::default()
    };
    assert_eq!(
        vdev_refusal(add(pool(), lone.clone(), false)),
        (VdevClass::Special, 0, VdevRefusal::NoRedundancy)
    );
    add(pool(), lone, true).unwrap();
    add(pool(), storage(mirror_of(&["/a", "/b"])), true).unwrap();
}

#[test]
fn a_disk_being_replaced_is_held_up_to_added_vdevs_as_the_disk_it_was() {
    let mut old = vdev("disk", 0, 11, &[], Vec::new());
    old.push_string("path", "/dev/old").unwrap();
    let mut new = vdev("file", 1, 12, &[], Vec::new());
    new.push_string("path", "/new").unwrap();
    let pool = || pool_of(5000, vec![vdev("replacing", 0, 1, &[], vec![old.clone(), new.clone()])]);
    add(pool(), storage(VdevSpec::Device(Device::Disk("/dev/x"))), false).unwrap();
    assert_eq!(
        vdev_refusal(add(pool(), storage(mirror_of(&["/a", "/b"])), false)),
        (VdevClass::Storage, 0, VdevRefusal::NotLikePool)
    );
}

#[test]
fn nothing_to_add_reads_nothing_and_a_dry_run_adds_and_logs_nothing() {
    let (zfs, log) = Fake::new(pool()).kernel();
    let mut args = AddVdevsArgs {
        pool: "tank",
        ..AddVdevsArgs::default()
    };
    assert!(matches!(
        zfs.add_vdevs(&args),
        Err(Error::PoolRefused {
            reason: PoolRefusal::NothingToAdd,
            ..
        })
    ));
    assert!(log.lock().unwrap().is_empty());
    args.vdevs = storage(mirror_of(&["/a", "/b"]));
    args.dry_run = true;
    zfs.add_vdevs(&args).unwrap();
    assert_eq!(changes(&log), []);
}

#[test]
fn a_device_is_attached_to_the_vdev_its_name_finds_without_the_ignored_ashift_and_a_full_mirror_or_raidz_needs_force() {
    let (zfs, log) = Fake::new(pool()).prop("ashift", 12u64).kernel();
    let mut args = AttachVdevArgs {
        pool: "tank",
        device: "/f12",
        new_device: Device::File("/new"),
        rebuild: true,
        force: false,
    };
    zfs.attach_vdev(&args).unwrap();
    let sent = changes(&log);
    let fields = (sent[0].ioc, sent[0].guid, sent[0].cookie, sent[0].simple);
    assert_eq!(fields, (Some(Ioc::VdevAttach), 12, 0, 1));
    assert_eq!(leaves(sent[0].list.as_ref().unwrap()), [leaf("file", "/new", None)]);
    assert_eq!(reads(&log, Ioc::PoolGetProps), 0);
    assert_eq!(sent[1], history("zpool attach -s tank /f12 /new"));
    for (kind, width, most) in [("mirror", 4, 4), ("raidz", 15, 15)] {
        let full = pool_of(5000, vec![vdev(kind, 0, 1, &[("nparity", 1)], files(11, width))]);
        let (zfs, log) = Fake::new(full).kernel();
        args.force = false;
        assert_eq!(device_refusal(zfs.attach_vdev(&args)), DeviceRefusal::TooWide { most });
        assert_eq!(changes(&log), []);
        args.force = true;
        zfs.attach_vdev(&args).unwrap();
        let room = pool_of(5000, vec![vdev(kind, 0, 1, &[("nparity", 1)], files(11, width - 1))]);
        args.force = false;
        Fake::new(room).kernel().0.attach_vdev(&args).unwrap();
    }
}

#[test]
fn hot_spares_and_cache_devices_are_refused_where_libzfs_refuses_them_and_unknown_names_everywhere() {
    let (zfs, log) = Fake::new(pool()).kernel();
    for (device, reason) in [
        ("/spare", DeviceRefusal::HotSpare),
        ("/cache", DeviceRefusal::CacheDevice),
        ("/nowhere", DeviceRefusal::NotFound),
    ] {
        let attach = AttachVdevArgs {
            pool: "tank",
            device,
            new_device: Device::File("/new"),
            rebuild: false,
            force: true,
        };
        assert_eq!(device_refusal(zfs.attach_vdev(&attach)), reason, "{device}");
        let replace = ReplaceVdevArgs {
            pool: "tank",
            device,
            new_device: Some(Device::File("/new")),
            rebuild: false,
        };
        assert_eq!(device_refusal(zfs.replace_vdev(&replace)), reason, "{device}");
        assert_eq!(device_refusal(zfs.detach_vdev("tank", device)), reason, "{device}");
    }
    assert_eq!(changes(&log), []);
    for device in ["/spare", "/cache"] {
        zfs.remove_vdev("tank", device).unwrap();
    }
    let removed: Vec<u64> = changes(&log)
        .iter()
        .filter(|sent| sent.ioc == Some(Ioc::VdevRemove))
        .map(|sent| sent.guid)
        .collect();
    assert_eq!(removed, [31, 41]);
    let unknown = zfs.detach_vdev("tank", "/nowhere");
    assert_eq!(unknown.unwrap_err().errno(), Some(Errno::ENODEV));
}

#[test]
fn a_device_replaced_by_itself_is_the_disk_or_file_at_its_path_and_an_interior_vdev_cannot_replace_itself() {
    let mut disk = vdev("disk", 2, 22, &[("whole_disk", 1)], Vec::new());
    disk.push_string("path", "/dev/sdz1").unwrap();
    let config = pool_of(5000, vec![vdev("mirror", 0, 1, &[], files(11, 2)), disk]);
    let (zfs, log) = Fake::new(config).kernel();
    let mut args = ReplaceVdevArgs {
        pool: "tank",
        device: "12",
        new_device: None,
        rebuild: false,
    };
    zfs.replace_vdev(&args).unwrap();
    args.device = "sdz";
    zfs.replace_vdev(&args).unwrap();
    args.device = "/f11";
    args.new_device = Some(Device::File("/g"));
    zfs.replace_vdev(&args).unwrap();
    let sent = changes(&log);
    let attached: Vec<(u64, u64, Vec<NvList>)> = sent
        .iter()
        .filter(|sent| sent.ioc == Some(Ioc::VdevAttach))
        .map(|sent| (sent.guid, sent.cookie, leaves(sent.list.as_ref().unwrap())))
        .collect();
    assert_eq!(
        attached,
        [
            (12, 1, vec![leaf("file", "/f12", None)]),
            (22, 1, vec![leaf("disk", "/dev/sdz1", None)]),
            (11, 1, vec![leaf("file", "/g", None)]),
        ]
    );
    let lines: Vec<&Sent> = sent.iter().filter(|sent| sent.history.is_some()).collect();
    assert_eq!(
        lines,
        [
            &history("zpool replace tank 12"),
            &history("zpool replace tank sdz"),
            &history("zpool replace tank /f11 /g"),
        ]
    );
    args.device = "mirror-0";
    args.new_device = None;
    assert_eq!(
        device_refusal(zfs.replace_vdev(&args)),
        DeviceRefusal::NotReplaceableByItself
    );
}

#[test]
fn a_log_device_of_a_pool_from_before_holes_is_not_removed_and_others_are() {
    let remove = |zfs: &Zfs, device| zfs.remove_vdev("tank", device);
    let (zfs, log) = Fake::new(pool_at(18)).kernel();
    assert_eq!(
        device_refusal(remove(&zfs, "/log")),
        DeviceRefusal::PoolVersion { least: 19 }
    );
    remove(&zfs, "/f11").unwrap();
    let (newer, newer_log) = Fake::new(pool_at(19)).kernel();
    remove(&newer, "/log").unwrap();
    let guids = |log: &Log| -> Vec<u64> {
        changes(log)
            .iter()
            .filter(|sent| sent.ioc == Some(Ioc::VdevRemove))
            .map(|sent| sent.guid)
            .collect()
    };
    assert_eq!((guids(&log), guids(&newer_log)), (vec![11], vec![21]));
}

#[test]
fn a_call_on_a_pool_that_is_not_imported_is_no_such_pool_and_an_error_of_one_that_is_stays_the_kernel_s() {
    let (zfs, _) = Fake::new(pool()).failing(Ioc::VdevRemove, Errno::ENOENT).kernel();
    let gone = zfs.detach_vdev("gone", "/f11");
    assert!(matches!(gone, Err(Error::NoSuchPool(pool)) if pool == "gone"));
    assert!(matches!(zfs.cancel_vdev_removal("gone"), Err(Error::NoSuchPool(_))));
    let kept = zfs.remove_vdev("tank", "/f11");
    assert!(matches!(kept, Err(Error::Ioctl(e)) if e.errno() == Some(Errno::ENOENT)));
}

#[test]
fn a_removal_is_canceled_with_the_cookie_the_kernel_reads_and_logged_as_zpool_remove_s() {
    let (zfs, log) = Fake::new(pool()).kernel();
    zfs.cancel_vdev_removal("tank").unwrap();
    let sent = changes(&log);
    assert_eq!((sent[0].ioc, sent[0].cookie), (Some(Ioc::VdevRemove), 1));
    assert_eq!(sent[1], history("zpool remove -s tank"));
}

#[test]
fn a_detach_sends_the_guid_its_name_finds_and_logs_the_name_given() {
    let (zfs, log) = Fake::new(pool()).kernel();
    zfs.detach_vdev("tank", "0xc").unwrap();
    let sent = changes(&log);
    assert_eq!((sent[0].ioc, sent[0].guid), (Some(Ioc::VdevDetach), 12));
    assert_eq!(sent[1], history("zpool detach tank 0xc"));
}

#[test]
fn a_new_device_whose_path_holds_a_nul_is_refused_rather_than_cut_short() {
    let (zfs, log) = Fake::new(pool()).kernel();
    let attach = AttachVdevArgs {
        pool: "tank",
        device: "/f11",
        new_device: Device::File("/new\0/f11"),
        rebuild: false,
        force: false,
    };
    assert_eq!(device_refusal(zfs.attach_vdev(&attach)), DeviceRefusal::NulInPath);
    let replace = ReplaceVdevArgs {
        pool: "tank",
        device: "/f11",
        new_device: Some(Device::Disk("/dev/sda\0")),
        rebuild: false,
    };
    assert_eq!(device_refusal(zfs.replace_vdev(&replace)), DeviceRefusal::NulInPath);
    assert_eq!(changes(&log), []);
}

#[test]
fn a_first_storage_vdev_wider_than_truenas_pylibzfs_adds_is_refused_unless_forced() {
    let five = || storage(mirror_of(&["/a", "/b", "/c", "/d", "/e"]));
    let wide = || pool_of(5000, vec![vdev("mirror", 0, 1, &[], files(11, 5))]);
    assert_eq!(
        vdev_refusal(add(wide(), five(), false)),
        (VdevClass::Storage, 0, VdevRefusal::TooManyDevices { most: 4 })
    );
    add(wide(), five(), true).unwrap();
}
