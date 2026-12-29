// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::{CString, OsStr};
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use truenas_nvpair::{DataType, NvList, NvValue};
use truenas_ros::AT_FDCWD;
use truenas_ros::sync_fs::dir::{NameKind, read_names};
use truenas_ros::sync_fs::{AtFlags, OFlag, OpenHow, ResolveFlag, Statx, StatxMask, openat2, statx};
use truenas_zfs_ioctl::Ioc;

use super::explain::{StatusExplanation, explain_import};
use super::find::SEARCH_DIRS;
use super::label::{device_size, first_label, is_aux};
use super::naming::real_path;
use super::status::{PoolStatus, check_import_status};
use super::vdevs::is_block_device;
use super::{Health, Host, PoolConfig};
use crate::error::Error;
use crate::zfs::Zfs;

/// The smallest device a vdev takes (`SPA_MINDEVSIZE`, `include/sys/fs/zfs.h`).
const SPA_MINDEVSIZE: u64 = 64 << 20;
const POOL_STATE_DESTROYED: u64 = 2;
/// The most top-level vdevs that a label can say its pool has. No pool has as many, and the kernel allocates memory for
/// each one, so a damaged label must not name more.
const MAX_TOP_LEVEL: u64 = 4096;

/// Where [`Zfs::importable_pools`] looks for pools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportSource<'a> {
    /// The labels of the block devices in the directories that `zpool import -s` searches by default, from
    /// `/dev/disk/by-vdev` to `/dev` (`zpool_default_import_path`, `lib/libzutil/os/linux/zutil_import_os.c`).
    /// `ZPOOL_IMPORT_PATH` is not read.
    #[default]
    DefaultDirectories,
    /// The labels of the block devices and files at the paths, and of those in each directory among them, as with
    /// `zpool import -d`. A path that does not exist is passed over.
    Paths(&'a [&'a Path]),
    /// The pools in a cache file such as `/etc/zfs/zpool.cache`, as with `zpool import -c`. Their devices are looked
    /// for only at the paths it holds.
    CacheFile(&'a Path),
}

/// A pool by its name, which several pools that are not imported can share, or by its GUID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PoolId<'a> {
    /// The name.
    Name(&'a str),
    /// The GUID.
    Guid(u64),
}

/// What [`Zfs::importable_pools`] looks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportablePoolsArgs<'a> {
    /// Where to look.
    pub source: ImportSource<'a>,
    /// The pool to look for, or `None` for each one.
    pub pool: Option<PoolId<'a>>,
    /// Whether destroyed pools are found too, which `zpool import` lists with `-D`. The [`PoolConfig::state`] of one
    /// is [`PoolState::Destroyed`](crate::PoolState::Destroyed).
    pub destroyed: bool,
}

/// A pool that is not imported, as [`Zfs::importable_pools`] found it, which [`Zfs::import_pool`] imports.
#[derive(Clone, Debug, PartialEq)]
pub struct ImportablePool {
    pub(super) raw: NvList,
    config: PoolConfig,
    status: PoolStatus,
}

impl ImportablePool {
    pub(super) fn new(raw: NvList, hostid: u64, supported: Option<&[String]>) -> Result<Self, Error> {
        let config = PoolConfig::new(Ioc::PoolTryimport, &raw)?;
        let status = check_import_status(&config, hostid, supported)?;
        Ok(Self { raw, config, status })
    }

    /// The pool's name.
    pub fn name(&self) -> &str {
        &self.config.name
    }

    /// The pool's GUID.
    pub fn guid(&self) -> u64 {
        self.config.guid
    }

    /// The configuration that the kernel made out when it tried to load the pool, with the state of each vdev. The
    /// host is the one that the pool's labels name, or the cache file.
    pub fn config(&self) -> &PoolConfig {
        &self.config
    }

    /// The health that `zpool import` shows, which is what the pool's would be once it is imported.
    pub fn health(&self) -> Health {
        let root = self.config.vdev_tree.stats.as_ref();
        root.map_or(Health::Unknown, |stats| Health::of(stats.state, stats.aux))
    }

    /// The status that `zpool import` explains (`zpool_import_status`, `lib/libzfs/libzfs_status.c`).
    pub fn status(&self) -> PoolStatus {
        self.status
    }

    /// What `zpool import` says about [`ImportablePool::status`] and about whether the pool can be imported. It gives
    /// no reason for [`PoolStatus::RemovedDev`] and [`PoolStatus::RebuildScrub`], which have the one of `zpool status`
    /// here. `None` when the status is [`PoolStatus::Ok`].
    pub fn status_explanation(&self) -> Option<StatusExplanation> {
        explain_import(&self.config, self.status)
    }
}

/// The pools that a search found, from [`Zfs::importable_pools`].
#[derive(Debug)]
pub struct ImportablePools<'a> {
    zfs: &'a Zfs,
    found: std::vec::IntoIter<NvList>,
    names: Names,
    host: Host,
}

impl Iterator for ImportablePools<'_> {
    type Item = Result<ImportablePool, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let found = self.found.next()?;
        Some(self.describe(&found))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.found.size_hint()
    }
}

impl ImportablePools<'_> {
    /// Has the kernel describe a pool, as `zutil_refresh_config` and `get_configs` do (`lib/libzutil/zutil_import.c`).
    fn describe(&mut self, found: &NvList) -> Result<ImportablePool, Error> {
        let mut raw = self
            .zfs
            .device()
            .pool_tryimport(found)
            .map_err(|e| super::import::import_failed(text(found, "name").unwrap_or_default(), e))?;
        if let Some(NvValue::Nvlist(root)) = raw.get_mut("vdev_tree") {
            for class in ["spares", "l2cache"] {
                if let Some(NvValue::NvlistArray(vdevs)) = root.get_mut(class) {
                    vdevs.iter_mut().for_each(|vdev| fix_paths(vdev, &self.names));
                }
            }
        }
        for (name, kind) in [("hostid", DataType::Uint64), ("hostname", DataType::String)] {
            raw.remove(name);
            copy(found, &mut raw, name, kind);
        }
        ImportablePool::new(raw, self.host.hostid(), self.host.supported(self.zfs))
    }
}

impl Zfs {
    /// The pools that could be imported, those that no pool of this host has the GUID of. It reads the label of each
    /// device, or the cache file, and puts together the configuration of each pool that it finds, as `zpool import`
    /// does (`zpool_search_import`, `lib/libzutil/zutil_import.c`). The iterator then has the kernel try to load each
    /// pool (`ZFS_IOC_POOL_TRYIMPORT`), which writes nothing to it but takes some seconds for a pool with `multihost`
    /// on. Reading a device and trying a pool need root.
    ///
    /// Each device of a pool has the path that its label holds if the search came across it, and otherwise the path
    /// of the first directory that the search found it in. A block device that something else holds, such as a member
    /// of a device-mapper device, is passed over, and so is one with no label that can be read.
    ///
    /// The search does not ask libblkid, which `zpool import` asks without `-s` or `-d`.
    ///
    /// # Errors
    ///
    /// [`Error::PoolSearch`] for a path given that exists and cannot be read, for a cache file that cannot be read or
    /// does not hold what ZFS writes in one, and when nothing was found but a device could not be opened for lack of
    /// the privilege. Those of [`Zfs::pool_names`]. From the iterator, which goes on with the next pool,
    /// [`Error::Import`] for a pool that the kernel cannot describe, with
    /// [`ImportError::BadConfig`](crate::ImportError::BadConfig) for a configuration it cannot use, such as that of a
    /// pool imported since the search, and with `EPERM` without the privilege.
    pub fn importable_pools(&self, args: &ImportablePoolsArgs<'_>) -> Result<ImportablePools<'_>, Error> {
        let (mut found, names) = match args.source {
            ImportSource::DefaultDirectories => scan(&SEARCH_DIRS.map(Path::new), false, args.pool)?,
            ImportSource::Paths(paths) => scan(paths, true, args.pool)?,
            ImportSource::CacheFile(path) => (cached_pools(path, args.pool)?, Names::default()),
        };
        found.retain(|pool| args.destroyed || number(pool, "state") != Some(POOL_STATE_DESTROYED));
        if !found.is_empty() {
            let imported = self.imported_guids()?;
            found.retain(|pool| number(pool, "pool_guid").is_none_or(|guid| !imported.contains(&guid)));
        }
        Ok(ImportablePools {
            zfs: self,
            found: found.into_iter(),
            names,
            host: Host::default(),
        })
    }

    fn imported_guids(&self) -> Result<HashSet<u64>, Error> {
        let pools = self.imported_pools()?;
        let guids = pools.iter().filter_map(|pool| match pool.value() {
            NvValue::Nvlist(config) => number(config, "pool_guid"),
            _ => None,
        });
        Ok(guids.collect())
    }
}

fn number(list: &NvList, name: &str) -> Option<u64> {
    list.lookup(name).ok()
}

fn text<'a>(list: &'a NvList, name: &str) -> Option<&'a str> {
    list.lookup(name).ok()
}

/// Copies the pair of a name if it has the type that ZFS gives it.
fn copy(from: &NvList, to: &mut NvList, name: &str, kind: DataType) {
    if let Some(value) = from.get(name).filter(|value| value.data_type() == kind) {
        to.push(name, value.clone()).expect("a short name");
    }
}

fn is_wanted(pool: &NvList, wanted: Option<PoolId<'_>>) -> bool {
    match wanted {
        None => true,
        Some(PoolId::Name(name)) => text(pool, "name") == Some(name),
        Some(PoolId::Guid(guid)) => number(pool, "pool_guid") == Some(guid),
    }
}

/// The pools in a cache file, as `zpool_find_import_cached` takes them. The kernel takes the name of the file in a
/// configuration as the sign that the devices may have changed since it was written (`spa_tryimport`,
/// `module/zfs/spa.c`).
fn cached_pools(path: &Path, wanted: Option<PoolId<'_>>) -> Result<Vec<NvList>, Error> {
    let failed = |source| search_failed(path, source);
    let malformed = || failed(io::Error::new(io::ErrorKind::InvalidData, "not a ZFS cache file"));
    let packed = read_file(path).map_err(failed)?;
    let file = CString::new(path.as_os_str().as_bytes()).map_err(|e| failed(e.into()))?;
    let mut pools = Vec::new();
    for pool in NvList::unpack(&packed).map_err(|_| malformed())? {
        let (_, NvValue::Nvlist(mut config)) = pool.into_parts() else {
            return Err(malformed());
        };
        if is_wanted(&config, wanted) {
            config
                .add("cachefile", NvValue::String(file.clone()))
                .expect("a short name");
            pools.push(config);
        }
    }
    Ok(pools)
}

fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    let mut file = open_to_read(path, OFlag::empty())?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn search_failed(path: &Path, source: io::Error) -> Error {
    Error::PoolSearch {
        path: path.to_owned(),
        source,
    }
}

/// Opens a path through its symlinks, as the kernel opens a vdev by it, but through no magic link of procfs, which
/// could name another file to the kernel.
fn open(path: &Path, flags: OFlag) -> io::Result<File> {
    let how = OpenHow::new()
        .flags(flags | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_NO_MAGICLINKS);
    Ok(openat2(AT_FDCWD, path, how).map(File::from)?)
}

fn open_to_read(path: &Path, flags: OFlag) -> io::Result<File> {
    open(path, flags | OFlag::O_RDONLY | OFlag::O_NONBLOCK | OFlag::O_NOCTTY)
}

/// A path that leads to a device, and the place of the search path that it came from.
#[derive(Debug)]
struct Entry {
    path: PathBuf,
    order: usize,
}

/// The paths that a search looks at, as `zpool_find_import_scan` collects them.
fn entries(paths: &[&Path]) -> Result<Vec<Entry>, Error> {
    let mut entries = Vec::new();
    for (order, &given) in paths.iter().enumerate() {
        let failed = |source| search_failed(given, source);
        let path = std::path::absolute(given).map_err(failed)?;
        let found = match open(&path, OFlag::O_PATH) {
            Ok(file) => file.metadata().map_err(failed)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(failed(e)),
        };
        if !found.is_dir() {
            let entry = match (path.parent().and_then(real_path), path.file_name()) {
                (Some(parent), Some(name)) => parent.join(name),
                _ => path,
            };
            entries.push(Entry { path: entry, order });
            continue;
        }
        let dir = open(&path, OFlag::O_RDONLY | OFlag::O_DIRECTORY).map_err(failed)?;
        let names = read_names(&dir).map_err(|e| failed(e.into()))?;
        let dir = real_path(&path).unwrap_or(path);
        let names = names.into_iter().filter(|name| name.kind != NameKind::Dir);
        entries.extend(names.map(|name| Entry {
            path: dir.join(OsStr::from_bytes(&name.name)),
            order,
        }));
    }
    entries.sort_by(|a, b| (a.order, &a.path).cmp(&(b.order, &b.path)));
    Ok(entries)
}

/// What a path leads to, which is the same for each path of a device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Identity {
    BlockDevice { major: u32, minor: u32 },
    File { major: u32, minor: u32, inode: u64 },
}

impl Identity {
    fn new(stat: &Statx) -> Option<Self> {
        let raw = stat.raw();
        if is_block_device(stat) {
            return Some(Self::BlockDevice {
                major: raw.stx_rdev_major,
                minor: raw.stx_rdev_minor,
            });
        }
        (stat.is_regular() && stat.size() >= SPA_MINDEVSIZE).then(|| Self::File {
            major: stat.dev_major(),
            minor: stat.dev_minor(),
            inode: stat.ino(),
        })
    }

    fn of(file: &File) -> Option<Self> {
        let mask = StatxMask::TYPE | StatxMask::SIZE | StatxMask::INO;
        Self::new(&statx(file, "", AtFlags::AT_EMPTY_PATH, mask).ok()?)
    }
}

/// A block device or file that could hold a vdev, with every path of it that the search came across.
#[derive(Debug)]
struct Device {
    identity: Identity,
    entries: Vec<Entry>,
}

fn devices(entries: Vec<Entry>, files: bool) -> Vec<Device> {
    let mut devices: Vec<Device> = Vec::new();
    let mut known = HashMap::new();
    for entry in entries {
        let Some(identity) = open(&entry.path, OFlag::O_PATH)
            .ok()
            .and_then(|file| Identity::of(&file))
            .filter(|identity| files || matches!(identity, Identity::BlockDevice { .. }))
        else {
            continue;
        };
        match known.get(&identity) {
            Some(&at) => {
                let device: &mut Device = &mut devices[at];
                device.entries.push(entry);
            }
            None => {
                known.insert(identity, devices.len());
                devices.push(Device {
                    identity,
                    entries: vec![entry],
                });
            }
        }
    }
    devices
}

/// What was read from a device.
#[derive(Debug)]
struct Labelled {
    label: NvList,
    copies: usize,
    entries: Vec<Entry>,
}

impl Device {
    fn open(&self, flags: OFlag) -> io::Result<File> {
        let file = open_to_read(&self.entries[0].path, flags)?;
        match Identity::of(&file) {
            Some(identity) if identity == self.identity => Ok(file),
            _ => Err(io::ErrorKind::NotFound.into()),
        }
    }

    /// The label of the device, past the page cache if it can be read so.
    fn label(&self) -> io::Result<Option<(NvList, usize)>> {
        let file = self.open(OFlag::O_DIRECT).or_else(|e| match e.kind() {
            io::ErrorKind::InvalidInput => self.open(OFlag::empty()),
            _ => Err(e),
        })?;
        first_label(&file, device_size(&file)?)
    }

    /// Whether nothing else holds the block device.
    fn is_free(&self) -> bool {
        self.open(OFlag::O_EXCL).is_ok()
    }
}

/// Reads the labels of the devices, several at a time, and returns them in the order of the devices.
fn labels(devices: &[Device]) -> Vec<io::Result<Option<(NvList, usize)>>> {
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(device) = devices.get(at) else {
                return done;
            };
            done.push((at, device.label()));
        }
    };
    let threads = thread::available_parallelism().map_or(1, |cpus| cpus.get() * 2);
    let mut done = thread::scope(|scope| {
        let others: Vec<_> = (1..threads.min(devices.len()))
            .map_while(|_| thread::Builder::new().spawn_scoped(scope, work).ok())
            .collect();
        let mut done = work();
        for other in others {
            done.extend(other.join().unwrap_or_else(|panic| resume_unwind(panic)));
        }
        done
    });
    done.sort_unstable_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, label)| label).collect()
}

/// Reads the labels of the devices at the paths and puts together the pools that they describe, with the paths by
/// which each device was found.
fn scan(paths: &[&Path], files: bool, wanted: Option<PoolId<'_>>) -> Result<(Vec<NvList>, Names), Error> {
    let devices = devices(entries(paths)?, files);
    let read = labels(&devices);
    let mut denied = None;
    let mut found = Vec::new();
    for (device, label) in devices.into_iter().zip(read) {
        match label {
            Ok(Some((label, copies))) => {
                if (is_aux(&label) || is_wanted(&label, wanted)) && device.is_free() {
                    found.push(Labelled {
                        label,
                        copies,
                        entries: device.entries,
                    });
                }
            }
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                denied.get_or_insert((device, e));
            }
            Ok(None) | Err(_) => {}
        }
    }
    let (pools, names) = assemble(found);
    match denied {
        Some((device, e)) if pools.is_empty() => Err(search_failed(&device.entries[0].path, e)),
        _ => Ok((pools, names)),
    }
}

/// The paths of each device by the GUID in its label.
type Names = HashMap<u64, Vec<Name>>;

#[derive(Debug)]
struct Name {
    path: CString,
    copies: usize,
    order: usize,
}

/// The label of a device that is part of a pool.
struct Member {
    pool_guid: u64,
    txg: u64,
    top: NvList,
    id: u64,
    label: NvList,
}

impl Member {
    /// `None` for a label that lacks what ZFS writes to each device of a pool. A device gets a label without its
    /// transaction group before its pool is created (`vdev_label_init`, `module/zfs/vdev_label.c`).
    fn new(mut label: NvList) -> Option<Self> {
        let top = match label.get_mut("vdev_tree") {
            Some(NvValue::Nvlist(top)) => std::mem::take(top),
            _ => return None,
        };
        let id = number(&top, "id").filter(|&id| id < MAX_TOP_LEVEL)?;
        text(&label, "name")?;
        for name in ["version", "state", "guid", "top_guid"] {
            number(&label, name)?;
        }
        if number(&label, "vdev_children").is_some_and(|children| children > MAX_TOP_LEVEL) {
            return None;
        }
        Some(Self {
            pool_guid: number(&label, "pool_guid")?,
            txg: number(&label, "txg").filter(|&txg| txg != 0)?,
            top,
            id,
            label,
        })
    }
}

/// Puts together the configuration of each pool that the labels describe, as `add_config` and `get_configs` do
/// (`lib/libzutil/zutil_import.c`).
fn assemble(found: Vec<Labelled>) -> (Vec<NvList>, Names) {
    let mut names = Names::new();
    let mut pools: BTreeMap<u64, Vec<Member>> = BTreeMap::new();
    for Labelled { label, copies, entries } in found {
        let Some(guid) = number(&label, "guid") else {
            continue;
        };
        if !is_aux(&label) {
            let Some(member) = Member::new(label) else {
                continue;
            };
            pools.entry(member.pool_guid).or_default().push(member);
        }
        let paths = entries.into_iter().filter_map(|entry| {
            Some(Name {
                path: CString::new(entry.path.into_os_string().into_vec()).ok()?,
                copies,
                order: entry.order,
            })
        });
        names.entry(guid).or_default().extend(paths);
    }
    let pools = pools
        .into_iter()
        .map(|(guid, members)| pool_config(guid, members, &names));
    (pools.collect(), names)
}

/// The configuration of a pool. The newest label describes the pool and says how many top-level vdevs it has, and the
/// newest label of each top-level vdev describes that one. The kernel checks that each vdev is at the place of its id,
/// so one that no label describes leaves a placeholder.
fn pool_config(guid: u64, mut members: Vec<Member>, names: &Names) -> NvList {
    members.sort_by_key(|member| Reverse(member.txg));
    let mut config = NvList::new();
    for (name, kind) in [
        ("version", DataType::Uint64),
        ("pool_guid", DataType::Uint64),
        ("name", DataType::String),
        ("comment", DataType::String),
        ("compatibility", DataType::String),
        ("state", DataType::Uint64),
        ("hostid", DataType::Uint64),
        ("hostname", DataType::String),
        ("vdev_children", DataType::Uint64),
        ("hole_array", DataType::Uint64Array),
    ] {
        copy(&members[0].label, &mut config, name, kind);
    }
    let holes = match config.get("hole_array") {
        Some(NvValue::Uint64Array(holes)) => holes.clone(),
        _ => Vec::new(),
    };
    let mut tops = BTreeMap::new();
    for member in members {
        tops.entry(member.id).or_insert(member.top);
    }
    let last = tops.last_key_value().map_or(0, |(id, _)| id + 1);
    let children = (0..number(&config, "vdev_children").unwrap_or(last)).map(|id| {
        tops.remove(&id).unwrap_or_else(|| {
            let kind = if holes.contains(&id) { "hole" } else { "missing" };
            vdev(kind, id, 0)
        })
    });
    let children: Vec<NvList> = children.collect();
    let mut root = vdev("root", 0, guid);
    root.push("children", NvValue::NvlistArray(children))
        .expect("a short name");
    fix_paths(&mut root, names);
    config.push("vdev_tree", NvValue::Nvlist(root)).expect("a short name");
    config
}

fn vdev(kind: &str, id: u64, guid: u64) -> NvList {
    let mut vdev = NvList::new();
    vdev.push_string("type", kind).expect("a short name");
    vdev.push("id", id).expect("a short name");
    vdev.push("guid", guid).expect("a short name");
    vdev
}

/// Gives each leaf beneath a vdev the path it was found by, as `fix_paths` does (`lib/libzutil/zutil_import.c`). That
/// is the one it has if the search came across it, or else one of those with the most labels, from the first place
/// searched. The physical path and enclosure slot of a disk are dropped, and the device id of a partition, as they may
/// be those of another place. Only udev, which libzutil asks, has the new ones.
fn fix_paths(vdev: &mut NvList, names: &Names) {
    if let Some(NvValue::NvlistArray(children)) = vdev.get_mut("children") {
        children.iter_mut().for_each(|child| fix_paths(child, names));
        return;
    }
    let Some(known) = number(vdev, "guid").and_then(|guid| names.get(&guid)) else {
        return;
    };
    let is_own = |name: &Name| matches!(vdev.get("path"), Some(NvValue::String(path)) if *path == name.path);
    let best = known.iter().max_by(|a, b| {
        (is_own(a).cmp(&is_own(b)))
            .then(a.copies.cmp(&b.copies))
            .then(b.order.cmp(&a.order))
            .then_with(|| b.path.cmp(&a.path))
    });
    let Some(best) = best else {
        return;
    };
    let path = NvValue::String(best.path.clone());
    vdev.add("path", path).expect("a short name");
    if text(vdev, "type") == Some("disk") {
        vdev.remove("phys_path");
        vdev.remove("vdev_enc_sysfs_path");
        if number(vdev, "whole_disk") != Some(1) {
            vdev.remove("devid");
        }
    }
}

/// The assembly of a pool's configuration for the fuzz targets.
#[cfg(feature = "__fuzz")]
pub mod fuzz {
    use truenas_nvpair::NvList;

    use super::{Entry, Labelled, assemble};

    /// The configurations that a search puts together for devices with the labels, each found at a path of its own.
    pub fn pools_of(labels: Vec<NvList>) -> Vec<NvList> {
        let found = labels.into_iter().enumerate().map(|(order, label)| Labelled {
            label,
            copies: 1,
            entries: vec![Entry {
                path: format!("/dev/d{order}").into(),
                order,
            }],
        });
        assemble(found.collect()).0
    }
}

#[cfg(test)]
mod tests;
