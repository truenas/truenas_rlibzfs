// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

use truenas_nvpair::NvList;
use truenas_ros::AT_FDCWD;
use truenas_ros::errno::Errno as OsErrno;
use truenas_ros::mount::{
    FsConfig, FsmountFlags, FsopenFlags, MntFlags, MountAttr, MoveMountFlags, StatmountMask, fsconfig, fsmount, fsopen,
    move_mount, umount2,
};
use truenas_ros::sync_fs::dir::read_names_with;
use truenas_ros::sync_fs::{
    AtFlags, Mode, OFlag, OpenHow, ResolveFlag, StatxMask, ZfsAttr, fget_zfs_attrs, fset_zfs_attrs, fstatfs, mkdirat,
    openat2, statx, unlinkat,
};
use truenas_zfs_ioctl::{
    DatasetListArgs, Errno, Ioc, Objset, ObjsetMask, ObjsetStats, ObjsetStatsArgs, ObjsetType, PoolGetPropsArgs,
};

use super::encryption::{KeySource, LoadEncryptionKeyArgs, ZFS_KEYSTATUS_UNAVAILABLE};
#[cfg(test)]
use super::mounts::fake;
use super::mounts::{
    MountLookup, ResourceMount, ZFS_SUPER_MAGIC, mount_id_at, mounts_error, path_how, points_in_the_way,
};
use super::name::check_name;
use super::props::{Context, resource_props};
use super::{ResourceRefusal, ZfsType, kind_of, pool_of, resource_refused};
use crate::error::Error;
use crate::pool::altroot::altroot_in;
use crate::pool::vdevs::{PoolRefusal, pool_refused};
use crate::props::{ZfsProp, ZfsPropSet, ZfsProps, ZfsTypes, prop_number, prop_string};
use crate::zfs::Zfs;

mod changelist;
#[cfg(test)]
mod tests;

pub(crate) use changelist::Changelist;

/// Mount options that take the place of a property's value for one mount, as `zfs mount -o` gives them, and that
/// `zfs get` then shows with the source `temporary`. `None` keeps the property's value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MountOptions {
    /// `atime` or `noatime`.
    pub atime: Option<bool>,
    /// `relatime`, or `strictatime` for false, which counts only while `atime` is on, as the property does.
    pub relatime: Option<bool>,
    /// `dev` or `nodev`.
    pub devices: Option<bool>,
    /// `exec` or `noexec`.
    pub exec: Option<bool>,
    /// `ro` or `rw`. A filesystem of a pool imported read-only is mounted read-only whatever this says.
    pub readonly: Option<bool>,
    /// `suid` or `nosuid`.
    pub setuid: Option<bool>,
    /// `noxattr`, `saxattr` or `dirxattr`.
    pub xattr: Option<MountXattr>,
}

/// How a mount keeps extended attributes, in place of the `xattr` property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountXattr {
    /// None are kept (`noxattr`).
    Off,
    /// In the system attributes of each file (`saxattr`, the property's `sa`).
    Sa,
    /// In a hidden directory of each file (`dirxattr`, the property's `dir`).
    Dir,
}

/// What [`Zfs::mount_resource`] mounts.
#[derive(Clone, Copy, Debug, Default)]
pub struct MountResourceArgs<'a> {
    /// The filesystem, or a snapshot, by its full name.
    pub resource: &'a str,
    /// Where to mount it, in place of its `mountpoint`. A snapshot is mounted only where this says.
    pub mount_point: Option<&'a str>,
    /// The options that take the place of the properties for this mount.
    pub options: MountOptions,
    /// Whether a filesystem with `canmount=off`, or a redacted one, is mounted too.
    pub force: bool,
    /// Whether the key of an encrypted filesystem is loaded from its encryption root's `keylocation` when it is not
    /// loaded, as [`KeySource::KeyLocationProperty`] loads it.
    pub load_key: bool,
    /// Whether the filesystems beneath are mounted too, each that `zfs mount -a` would mount, at its `mountpoint`.
    /// A `zoned` one is mounted too, though `zfs mount -a` skips it.
    pub recursive: bool,
}

/// What [`Zfs::unmount_resource`] unmounts.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnmountResourceArgs<'a> {
    /// The filesystem, or a snapshot, by its full name.
    pub resource: &'a str,
    /// The one mount of the resource to unmount, by its mount point, in place of each of its mounts.
    pub mount_point: Option<&'a str>,
    /// Whether each mounted filesystem beneath is unmounted too, but for one with `mountpoint=legacy`, as
    /// `zfs_unmountall` unmounts them.
    pub recursive: bool,
    /// Whether the mounts are unmounted with `MNT_FORCE`, as `zfs unmount -f` unmounts them. ZFS on Linux ignores the
    /// flag, so a busy mount stays.
    pub force: bool,
    /// Whether a busy mount is detached now and unmounted when it is no longer busy (`MNT_DETACH`).
    pub lazy: bool,
    /// Whether the key of each encryption root among what was asked to be unmounted is unloaded afterwards, whether
    /// or not it was mounted, as `zfs_unmount` unloads it with `MS_CRYPT`. truenas_pylibzfs unloads it unless told
    /// not to; this unloads it only when told to.
    pub unload_key: bool,
}

const MOUNT_PROPS: ZfsPropSet = ZfsPropSet::of(&[
    ZfsProp::Mountpoint,
    ZfsProp::Canmount,
    ZfsProp::Encryption,
    ZfsProp::Keystatus,
    ZfsProp::EncryptionRoot,
    ZfsProp::Overlay,
    ZfsProp::Atime,
    ZfsProp::Relatime,
    ZfsProp::Devices,
    ZfsProp::Exec,
    ZfsProp::Readonly,
    ZfsProp::Setuid,
    ZfsProp::Nbmand,
    ZfsProp::SelinuxContext,
    ZfsProp::SelinuxFscontext,
    ZfsProp::SelinuxDefcontext,
    ZfsProp::SelinuxRootcontext,
]);

const KEY_AVAILABLE: u64 = 2;
const CANMOUNT_ON: u64 = 1;

struct Read {
    name: String,
    kind: ZfsType,
    redacted: bool,
    props: ZfsProps,
}

#[derive(Debug, PartialEq, Eq)]
struct Planned {
    name: String,
    point: String,
    overlay: bool,
    key_root: Option<String>,
    settings: Settings,
}

#[derive(Debug, PartialEq, Eq)]
struct Settings {
    options: Vec<(&'static str, Option<String>)>,
    attr: MountAttr,
}

pub(crate) fn on(props: &ZfsProps, prop: ZfsProp) -> bool {
    props.number(prop).unwrap_or(prop.desc().default_number) != 0
}

/// The most bytes of a value, with its NUL, that `fsconfig` takes (`strndup_user` in `fs/fsopen.c`).
const FSCONFIG_VALUE_MAX: usize = 256;

/// The options and flags of a mount in the order `zfs_mount_at` builds them (`lib/libzfs/libzfs_mount.c`). The
/// read-only pool's `ro` comes first, then each property of `zfs_add_options` that `given` does not replace, then the
/// SELinux contexts and `mntpoint=` of `zfs_adjust_mount_options` (`lib/libzfs/os/linux/libzfs_mount_os.c`). A mount
/// point too long for `fsconfig` goes without `mntpoint=`, since `zfsctl_snapshot_mount` finds it itself.
fn settings(props: &ZfsProps, pool_readonly: bool, given: &MountOptions, point: &str) -> Settings {
    let pick = |prop, given: Option<bool>| given.unwrap_or_else(|| on(props, prop));
    let atime = pick(ZfsProp::Atime, given.atime);
    let relatime = pick(ZfsProp::Relatime, given.relatime);
    let devices = pick(ZfsProp::Devices, given.devices);
    let exec = pick(ZfsProp::Exec, given.exec);
    let readonly = pool_readonly || pick(ZfsProp::Readonly, given.readonly);
    let setuid = pick(ZfsProp::Setuid, given.setuid);
    let choose = |yes: bool, on: &'static str, off: &'static str| (if yes { on } else { off }, None);
    let mut options = vec![choose(atime, "atime", "noatime")];
    if atime {
        options.push(choose(relatime, "relatime", "strictatime"));
    }
    options.extend([
        choose(devices, "dev", "nodev"),
        choose(exec, "exec", "noexec"),
        choose(readonly, "ro", "rw"),
        choose(setuid, "suid", "nosuid"),
        choose(on(props, ZfsProp::Nbmand), "mand", "nomand"),
    ]);
    if let Some(xattr) = given.xattr {
        options.push(match xattr {
            MountXattr::Off => ("noxattr", None),
            MountXattr::Sa => ("saxattr", None),
            MountXattr::Dir => ("dirxattr", None),
        });
    }
    let context = |prop: ZfsProp| props.string(prop).filter(|value| *value != "none").map(str::to_owned);
    match context(ZfsProp::SelinuxContext) {
        Some(value) => options.push(("context", Some(value))),
        None => {
            for (prop, key) in [
                (ZfsProp::SelinuxFscontext, "fscontext"),
                (ZfsProp::SelinuxDefcontext, "defcontext"),
                (ZfsProp::SelinuxRootcontext, "rootcontext"),
            ] {
                if let Some(value) = context(prop) {
                    options.push((key, Some(value)));
                }
            }
        }
    }
    if point.len() < FSCONFIG_VALUE_MAX {
        options.push(("mntpoint", Some(point.to_owned())));
    }
    let mut attr = MountAttr::empty();
    for (set, flag) in [
        (readonly, MountAttr::RDONLY),
        (!setuid, MountAttr::NOSUID),
        (!devices, MountAttr::NODEV),
        (!exec, MountAttr::NOEXEC),
        (!atime, MountAttr::NOATIME),
        (atime && !relatime, MountAttr::STRICTATIME),
    ] {
        if set {
            attr |= flag;
        }
    }
    Settings { options, attr }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Asked {
    Named,
    Beneath,
    Again,
}

/// Whether `read` is mounted, and where, as `zfs_mount_at` and truenas_pylibzfs's `mount` decide it.
fn plan(
    read: &Read,
    args: &MountResourceArgs<'_>,
    pool_readonly: bool,
    asked: Asked,
) -> Result<Option<Planned>, ResourceRefusal> {
    let props = &read.props;
    let point = match ((asked == Asked::Named).then_some(args.mount_point).flatten(), read.kind) {
        (Some(point), _) => point.to_owned(),
        (None, ZfsType::Filesystem) => {
            let point = props.string(ZfsProp::Mountpoint).unwrap_or("none");
            if !point.starts_with('/') {
                return refuse(asked, ResourceRefusal::NoMountpoint(point.to_owned()));
            }
            point.to_owned()
        }
        (None, _) => return refuse(asked, ResourceRefusal::NoMountpoint("-".to_owned())),
    };
    if !point.starts_with('/') || point == "/" {
        return refuse(asked, ResourceRefusal::BadMountPoint(point));
    }
    if read.kind == ZfsType::Filesystem {
        let canmount = props.number(ZfsProp::Canmount).unwrap_or(CANMOUNT_ON);
        if canmount == 0 && !args.force || asked == Asked::Beneath && canmount != CANMOUNT_ON {
            return refuse(asked, ResourceRefusal::CanmountOff);
        }
    }
    if read.redacted && !args.force {
        return refuse(asked, ResourceRefusal::Redacted);
    }
    let encrypted = props.number(ZfsProp::Encryption).is_some_and(|cipher| cipher != 0);
    let key_root = if encrypted && props.number(ZfsProp::Keystatus) == Some(ZFS_KEYSTATUS_UNAVAILABLE) {
        if !args.load_key {
            return refuse(asked, ResourceRefusal::KeyNotLoaded);
        }
        Some(props.string(ZfsProp::EncryptionRoot).unwrap_or(&read.name).to_owned())
    } else {
        None
    };
    Ok(Some(Planned {
        name: read.name.clone(),
        overlay: on(props, ZfsProp::Overlay),
        settings: settings(props, pool_readonly, &args.options, &point),
        point,
        key_root,
    }))
}

fn plan_mounts(
    reads: &[(Read, bool)],
    args: &MountResourceArgs<'_>,
    pool_readonly: bool,
) -> Result<Vec<Planned>, ResourceRefusal> {
    let mut planned = Vec::new();
    for (at, (read, mounted)) in reads.iter().enumerate() {
        if !mounted {
            let asked = if at == 0 { Asked::Named } else { Asked::Beneath };
            planned.extend(plan(read, args, pool_readonly, asked)?);
        }
    }
    planned.sort_by(|a, b| mount_order(&a.point, &b.point));
    Ok(planned)
}

fn mount_read(name: &str, stats: &ObjsetStats, props: Option<&NvList>, altroot: Option<&str>) -> Result<Read, Error> {
    let ioc = Ioc::ObjsetStats;
    let (kind, head) = kind_of(ioc, name, stats)?;
    let props = resource_props(
        ioc,
        &Context {
            name,
            kind,
            head,
            stats: Some(stats),
            props,
            zplprops: None,
            mount: None,
            altroot,
            clones: None,
            wanted: MOUNT_PROPS,
            user: false,
        },
    )?;
    Ok(Read {
        name: name.to_owned(),
        kind,
        redacted: stats.redacted,
        props,
    })
}

fn refuse<T>(asked: Asked, reason: ResourceRefusal) -> Result<Option<T>, ResourceRefusal> {
    if asked == Asked::Named { Err(reason) } else { Ok(None) }
}

/// The order `mountpoint_cmp` (`lib/libzfs/libzfs_mount.c`) puts mount points in.
fn mount_order(a: impl AsRef<OsStr>, b: impl AsRef<OsStr>) -> Ordering {
    let key = |c: &u8| if *c == b'/' { 0 } else { *c };
    let (a, b) = (a.as_ref().as_bytes(), b.as_ref().as_bytes());
    a.iter().map(key).cmp(b.iter().map(key))
}

impl Zfs {
    /// Mounts a filesystem at its `mountpoint`, or a filesystem or snapshot where
    /// [`MountResourceArgs::mount_point`] says, as `zfs mount` does, with [`MountResourceArgs::recursive`] the
    /// filesystems beneath it too, a mount point before those beneath it. A resource already mounted is left as it
    /// is. A missing mount point directory is created, as `mkdirp` creates it, with mode 0755, and no path to one
    /// follows a symbolic link.
    ///
    /// A resource on its own is mounted without a look at the mount table, because finding that it is not mounted takes
    /// a system call for each mounted filesystem of its pool. The kernel is asked to refuse a second mount
    /// (`FSCONFIG_CMD_CREATE_EXCL`), and the resource is looked for only when something refuses it.
    ///
    /// The options are those `zfs mount` gives the kernel: each property of a mount's options, but where
    /// [`MountResourceArgs::options`] replaces it, read from the resource and not from a mount of it. A mount point
    /// of 256 bytes or more goes without `mntpoint=`, a value longer than `fsconfig` takes, and the module finds it
    /// itself when a snapshot is first mounted from `.zfs/snapshot` outside a chroot. The resource
    /// is refused with `canmount=off` or redacted unless [`MountResourceArgs::force`], with a `mountpoint` of
    /// `none` or `legacy`, a snapshot without a mount point, a mount point that is not an absolute path or is `/`,
    /// with its key not loaded unless [`MountResourceArgs::load_key`], and on a directory that is not empty while
    /// its `overlay` is off. A filesystem beneath is skipped for any of those, and for `canmount=noauto`, as
    /// `zfs mount -a` skips it. Nothing is logged to the pool's history, as truenas_pylibzfs logs nothing for it.
    ///
    /// Returns the resources it mounted, in the order it mounted them.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] for the resource itself, with nothing mounted. [`Error::Mount`] for a mount that
    /// failed, with those before it mounted, and the errors of the reads and of
    /// [`Zfs::load_encryption_key`].
    pub fn mount_resource(&self, args: &MountResourceArgs<'_>) -> Result<Vec<String>, Error> {
        let name = args.resource;
        check_name(name, ZfsTypes::FILESYSTEM.union(ZfsTypes::SNAPSHOT), false)?;
        let (altroot, pool_readonly) = self.mount_pool(name)?;
        let altroot = altroot.as_deref();
        let mut reads = vec![self.read_for_mount(name, altroot)?];
        if args.recursive && reads[0].kind == ZfsType::Filesystem {
            for child in self.filesystems_beneath(name)? {
                reads.push(mount_read(&child.name, &child.stats, child.props.as_ref(), altroot)?);
            }
        }
        let mut lookup = MountLookup::new(&self.mounts);
        let mut marked = Vec::with_capacity(reads.len());
        for read in reads {
            let mounted = args.recursive && lookup.point(&read.name)?.is_some();
            marked.push((read, mounted));
        }
        let planned = match plan_mounts(&marked, args, pool_readonly) {
            Err(_) if lookup.point(name)?.is_some() => return Ok(Vec::new()),
            planned => planned.map_err(|why| resource_refused(name, why))?,
        };
        drop(lookup);
        let mut lookup = MountLookup::new(&self.mounts);
        let mut loaded = HashSet::new();
        let mut mounted = Vec::with_capacity(planned.len());
        for mount in planned {
            if let Some(root) = mount.key_root.as_deref()
                && loaded.insert(root.to_owned())
            {
                self.load_encryption_key(&LoadEncryptionKeyArgs {
                    resource: root,
                    key: KeySource::KeyLocationProperty,
                })?;
            }
            if mount_one(&mount, &mut lookup)? {
                mounted.push(mount.name);
            }
        }
        Ok(mounted)
    }

    fn read_for_mount(&self, name: &str, altroot: Option<&str>) -> Result<Read, Error> {
        let found = self.device().objset_stats(&ObjsetStatsArgs {
            name,
            want: ObjsetMask::PROPS,
        })?;
        mount_read(name, &found.stats, found.props.as_ref(), altroot)
    }

    pub(crate) fn mount_new(&self, name: &str) -> Result<(), Error> {
        let (altroot, pool_readonly) = self.mount_pool(name)?;
        let read = self.read_for_mount(name, altroot.as_deref())?;
        let args = MountResourceArgs {
            resource: name,
            ..MountResourceArgs::default()
        };
        match plan(&read, &args, pool_readonly, Asked::Beneath) {
            Ok(Some(planned)) => mount_one(&planned, &mut MountLookup::new(&self.mounts)).map(drop),
            Ok(None) => Ok(()),
            Err(reason) => Err(resource_refused(name, reason)),
        }
    }

    /// Unmounts each mount of the pool's resources, and then removes the mount point directory of each filesystem
    /// unmounted that took it from its parent or had the default, as `zpool_disable_datasets` does
    /// (`lib/libzfs/libzfs_mount.c`). A directory whose filesystem or pool cannot be read is left, as libzfs leaves it.
    /// Unless `allowed`, a mount refuses the pool.
    pub(crate) fn unmount_pool(&self, pool: &str, allowed: bool) -> Result<(), Error> {
        let mut mounts = MountLookup::new(&self.mounts).mounts_in(pool, |source| pool_of(source) == pool)?;
        if mounts.is_empty() {
            return Ok(());
        }
        unmount_order(&mut mounts);
        let in_the_way = points_in_the_way(&mounts);
        if !allowed && !in_the_way.is_empty() {
            return Err(pool_refused(pool, PoolRefusal::Mounted(in_the_way)));
        }
        let mut points = Vec::new();
        if let Ok((altroot, _)) = self.mount_pool(pool) {
            let mut filesystems: Vec<&str> = mounts
                .iter()
                .map(|mount| mount.source.as_str())
                .filter(|source| !source.contains('@'))
                .collect();
            filesystems.sort_unstable();
            filesystems.dedup();
            for name in filesystems {
                if let Ok(read) = self.read_for_mount(name, altroot.as_deref()) {
                    points.extend(changelist::old_point(&read));
                }
            }
        }
        for mount in &mounts {
            unmount(mount, MntFlags::UMOUNT_NOFOLLOW)?;
        }
        points.sort_unstable_by(|a, b| b.cmp(a));
        for point in points {
            remove_mount_point(&point, false);
        }
        Ok(())
    }

    /// Each mount of the resources named, in the order they are unmounted.
    pub(crate) fn mounts_to_unmount<'n>(
        &self,
        names: impl IntoIterator<Item = &'n str>,
    ) -> Result<Vec<ResourceMount>, Error> {
        let mut mounts = MountLookup::new(&self.mounts).mounts_of(names)?;
        unmount_order(&mut mounts);
        Ok(mounts)
    }

    pub(crate) fn mount_pool(&self, name: &str) -> Result<(Option<String>, bool), Error> {
        let pool = self.device().pool_get_props(&PoolGetPropsArgs {
            pool: pool_of(name),
            opt_in: &[],
        })?;
        Ok((
            altroot_in(&pool)?,
            prop_number(&pool, "readonly").is_some_and(|ro| ro != 0),
        ))
    }

    fn filesystems_beneath(&self, top: &str) -> Result<Vec<Objset>, Error> {
        let mut found: Vec<Objset> = Vec::new();
        let mut parent = top.to_owned();
        let mut next = 0;
        loop {
            for child in self.device().dataset_list(&DatasetListArgs {
                parent: &parent,
                want: ObjsetMask::PROPS,
            })? {
                let child = child?;
                if child.stats.objset_type == ObjsetType::Filesystem {
                    found.push(child);
                }
            }
            let Some(objset) = found.get(next) else {
                return Ok(found);
            };
            parent = objset.name.clone();
            next += 1;
        }
    }

    /// Unmounts each mount of a filesystem or snapshot in the caller's mount namespace, or the one at
    /// [`UnmountResourceArgs::mount_point`], and with [`UnmountResourceArgs::recursive`] each mounted filesystem
    /// beneath it, deepest mount point first. A resource that is not mounted is left as it is, and so is a volume,
    /// which has no mount, but for its key with [`UnmountResourceArgs::unload_key`], as libzfs's `zfs_unmount`
    /// treats one (`lib/libzfs/libzfs_mount.c`).
    ///
    /// Each mount is unmounted by its path without following a symbolic link (`UMOUNT_NOFOLLOW`), and only when the
    /// path still leads to that mount, which is checked by its mount ID first. A mount that something else has since
    /// been mounted over fails with `EBUSY`, and the mount over it is left as it is. A snapshot of a filesystem that
    /// the kernel mounted at its `.zfs/snapshot` goes with the filesystem's mount. Nothing is logged to the pool's
    /// history, as truenas_pylibzfs logs nothing for it.
    ///
    /// With [`UnmountResourceArgs::unload_key`], a key that cannot be unloaded, such as one whose filesystem another
    /// mount namespace still mounts, stops the unloads, and each filesystem unmounted whose key is still loaded is
    /// mounted again at its mount point, shallowest first, as `zfs unmount -u` mounts them again
    /// (`changelist_remount_subtree`, `lib/libzfs/libzfs_changelist.c`).
    ///
    /// Returns the resources it unmounted, in the order it unmounted them.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] for a bad name or a mount point that is not a mount of the resource.
    /// [`Error::Unmount`] for a mount that could not be unmounted, with those before it unmounted, and the errors of
    /// the reads, of the mount table and of [`Zfs::unload_encryption_key`], after the filesystems are mounted again.
    pub fn unmount_resource(&self, args: &UnmountResourceArgs<'_>) -> Result<Vec<String>, Error> {
        let name = args.resource;
        check_name(name, ZfsTypes::FILESYSTEM.union(ZfsTypes::SNAPSHOT), false)?;
        let top = self.device().objset_stats(&ObjsetStatsArgs {
            name,
            want: ObjsetMask::PROPS,
        })?;
        let mut mounts = match args.mount_point {
            Some(point) => vec![mount_at(name, point)?],
            None if args.recursive => MountLookup::new(&self.mounts).mounts_in(pool_of(name), |source| {
                source == name
                    || source.strip_prefix(name).is_some_and(|rest| rest.starts_with('/')) && !source.contains('@')
            })?,
            None => MountLookup::new(&self.mounts).mounts_of([name])?,
        };
        let mut reads: HashMap<String, Option<NvList>> = HashMap::from([(name.to_owned(), top.props)]);
        if args.recursive {
            let mut legacy = HashSet::new();
            for mount in &mounts {
                if mount.source == name || reads.contains_key(&mount.source) {
                    continue;
                }
                let read = self.device().objset_stats(&ObjsetStatsArgs {
                    name: &mount.source,
                    want: ObjsetMask::PROPS,
                })?;
                if raw_mountpoint(read.props.as_ref()) == Some("legacy") {
                    legacy.insert(mount.source.clone());
                }
                reads.insert(mount.source.clone(), read.props);
            }
            mounts.retain(|mount| !legacy.contains(&mount.source));
        }
        unmount_order(&mut mounts);
        let mut flags = MntFlags::UMOUNT_NOFOLLOW;
        if args.force {
            flags |= MntFlags::MNT_FORCE;
        }
        if args.lazy {
            flags |= MntFlags::MNT_DETACH;
        }
        let mut unmounted: Vec<String> = Vec::new();
        for mount in &mounts {
            unmount(mount, flags)?;
            if !unmounted.contains(&mount.source) {
                unmounted.push(mount.source.clone());
            }
        }
        if args.unload_key {
            let top = (!unmounted.iter().any(|resource| resource == name)).then_some(name);
            for resource in unmounted.iter().map(String::as_str).chain(top) {
                let props = reads.get(resource).and_then(Option::as_ref);
                let root = props.and_then(|props| prop_string(props, ZfsProp::EncryptionRoot.name()));
                let status = props.and_then(|props| prop_number(props, ZfsProp::Keystatus.name()));
                if root == Some(resource)
                    && status == Some(KEY_AVAILABLE)
                    && let Err(e) = self.unload_encryption_key(resource)
                {
                    self.mount_again(name, &unmounted);
                    return Err(e);
                }
            }
        }
        Ok(unmounted)
    }

    fn mount_again(&self, top: &str, names: &[String]) {
        let Ok((altroot, pool_readonly)) = self.mount_pool(top) else {
            return;
        };
        let mut planned = Vec::new();
        for name in names.iter().filter(|name| !name.contains('@')) {
            let Ok(read) = self.read_for_mount(name, altroot.as_deref()) else {
                continue;
            };
            let args = MountResourceArgs {
                resource: name,
                ..MountResourceArgs::default()
            };
            if let Ok(Some(mount)) = plan(&read, &args, pool_readonly, Asked::Beneath) {
                planned.push(mount);
            }
        }
        self.mount_in_order(planned);
    }

    fn mount_in_order(&self, mut planned: Vec<Planned>) -> Vec<Error> {
        planned.sort_by(|a, b| mount_order(&a.point, &b.point));
        let mut lookup = MountLookup::new(&self.mounts);
        planned
            .iter()
            .filter_map(|mount| {
                let failed = mount_one(mount, &mut lookup).err()?;
                Some(not_mounted(&mount.name, failed))
            })
            .collect()
    }
}

pub(crate) fn own_mount_point(
    name: &str,
    stats: &ObjsetStats,
    props: Option<&NvList>,
    altroot: Option<&str>,
) -> Result<Option<String>, Error> {
    let read = mount_read(name, stats, props, altroot)?;
    Ok(read
        .props
        .string(ZfsProp::Mountpoint)
        .filter(|point| point.starts_with('/'))
        .map(str::to_owned))
}

pub(crate) fn removable_mount_point(
    name: &str,
    stats: &ObjsetStats,
    props: Option<&NvList>,
    altroot: Option<&str>,
) -> Result<Option<String>, Error> {
    Ok(changelist::old_point(&mount_read(name, stats, props, altroot)?))
}

pub(crate) fn remove_mount_point(point: &str, unlock: bool) {
    let path = Path::new(point);
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let Ok(dir) = openat2(AT_FDCWD, parent, path_how()) else {
        return;
    };
    let mut locked = None;
    if unlock {
        let how = OpenHow::new()
            .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS);
        if let Ok(open) = openat2(dir.as_fd(), name, how)
            && let Ok(attrs) = fget_zfs_attrs(&open)
            && attrs.contains(ZfsAttr::IMMUTABLE)
            && fset_zfs_attrs(&open, attrs - ZfsAttr::IMMUTABLE).is_ok()
        {
            locked = Some((open, attrs));
        }
    }
    if unlinkat(dir.as_fd(), name, true).is_err()
        && let Some((open, attrs)) = locked
    {
        let _ = fset_zfs_attrs(&open, attrs);
    }
}

/// Puts mounts in the order they are unmounted, with a mount point after those beneath it. Of two mounts at one
/// mount point, the newer covers the other and goes first.
fn unmount_order(mounts: &mut [ResourceMount]) {
    mounts.sort_by(|a, b| mount_order(&b.point, &a.point).then(b.id.cmp(&a.id)));
}

fn mount_at(name: &str, point: &str) -> Result<ResourceMount, Error> {
    let not_there = || resource_refused(name, ResourceRefusal::NotMountedAt(point.to_owned()));
    let id = match mount_id_at(Path::new(point)) {
        Ok(id) => id,
        Err(OsErrno::ENOENT | OsErrno::ENOTDIR | OsErrno::ELOOP) => return Err(not_there()),
        Err(e) => return Err(mounts_error(e)),
    };
    let mount = match truenas_ros::mount::statmount(
        id,
        StatmountMask::FS_TYPE | StatmountMask::SB_SOURCE | StatmountMask::MNT_POINT,
    ) {
        Ok(mount) => mount,
        Err(OsErrno::ENOENT) => return Err(not_there()),
        Err(e) => return Err(mounts_error(e)),
    };
    let at_root = mount.mnt_point.as_deref().and_then(Path::to_str) == Some(point);
    if mount.fs_type.as_deref() != Some("zfs") || mount.sb_source.as_deref() != Some(name) || !at_root {
        return Err(not_there());
    }
    Ok(ResourceMount {
        id,
        point: point.into(),
        source: name.to_owned(),
    })
}

fn raw_mountpoint(props: Option<&NvList>) -> Option<&str> {
    prop_string(props?, ZfsProp::Mountpoint.name())
}

/// Mounts a resource unless it is mounted, and returns whether it did. Finding that a name is not mounted takes a
/// system call for each mounted filesystem of its pool, so the kernel is asked to refuse a second mount instead, and a
/// resource is looked for only when its mount fails. The kernel also refuses one that only another mount namespace
/// mounts, which is then mounted without that flag.
fn mount_one(mount: &Planned, lookup: &mut MountLookup<'_>) -> Result<bool, Error> {
    let Err(refusal) = try_mount(mount, FsConfig::CreateExcl) else {
        return Ok(true);
    };
    if lookup.point(&mount.name)?.is_some() {
        return Ok(false);
    }
    if refusal.errno() != Some(Errno::EBUSY) {
        return Err(refusal);
    }
    try_mount(mount, FsConfig::Create).map(|()| true)
}

fn try_mount(mount: &Planned, create: FsConfig<'_>) -> Result<(), Error> {
    let point = Path::new(&mount.point);
    let os = |errno: OsErrno| Error::Mount {
        resource: mount.name.clone(),
        mount_point: point.to_owned(),
        source: std::io::Error::from_raw_os_error(errno as i32),
    };
    let dir = match openat2(AT_FDCWD, point, path_how()) {
        Err(OsErrno::ENOENT) => None,
        dir => Some(dir.map_err(os)?),
    };
    if !mount.overlay
        && let Some(dir) = &dir
        && !is_empty(dir.as_fd()).map_err(os)?
    {
        return Err(resource_refused(
            &mount.name,
            ResourceRefusal::NotEmpty(mount.point.clone()),
        ));
    }
    let dir = || dir.map_or_else(|| mount_point_dir(point), Ok);
    mount_on(&mount.name, &mount.settings, create, dir).map_err(os)
}

pub(crate) fn not_mounted(resource: &str, source: Error) -> Error {
    Error::NotMounted {
        resource: resource.to_owned(),
        source: Box::new(source),
    }
}

fn mount_point_dir(point: &Path) -> Result<OwnedFd, OsErrno> {
    match openat2(AT_FDCWD, point, path_how()) {
        Err(OsErrno::ENOENT) => {}
        other => return other,
    }
    let mut dir = openat2(AT_FDCWD, "/", path_how())?;
    for part in point.components() {
        let name = match part {
            Component::RootDir | Component::CurDir => continue,
            Component::ParentDir => {
                dir = openat2(dir.as_fd(), "..", path_how())?;
                continue;
            }
            Component::Normal(name) => Path::new(name),
            Component::Prefix(_) => return Err(OsErrno::EINVAL),
        };
        match mkdirat(dir.as_fd(), name, Mode::from_bits_truncate(0o755)) {
            Ok(()) | Err(OsErrno::EEXIST) => {}
            Err(e) => return Err(e),
        }
        dir = openat2(dir.as_fd(), name, path_how())?;
    }
    Ok(dir)
}

/// Whether the directory is empty, as `dir_is_empty` (`lib/libzfs/libzfs_mount.c`) finds it from its size on ZFS. A
/// ZFS directory's size is the number of its entries plus two.
fn is_empty(dir: BorrowedFd<'_>) -> Result<bool, OsErrno> {
    if fstatfs(dir)?.fs_type() == i64::from(ZFS_SUPER_MAGIC) {
        return Ok(statx(dir, "", AtFlags::AT_EMPTY_PATH, StatxMask::SIZE)?.size() <= 2);
    }
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS);
    let open = openat2(dir, ".", how)?;
    let mut empty = true;
    read_names_with(&open, |_, _| empty = false)?;
    Ok(empty)
}

/// `dir` makes a missing mount point once the kernel has the superblock, so that a refused mount leaves none behind.
fn mount_on(
    source: &str,
    settings: &Settings,
    create: FsConfig<'_>,
    dir: impl FnOnce() -> Result<OwnedFd, OsErrno>,
) -> Result<(), OsErrno> {
    #[cfg(test)]
    if let Some(mounted) = fake::mount(source, &create) {
        return mounted.and_then(|()| dir()).map(drop);
    }
    let fs = fsopen("zfs", FsopenFlags::FSOPEN_CLOEXEC)?;
    fsconfig(
        &fs,
        FsConfig::String {
            key: "source",
            value: source,
        },
    )?;
    for (key, value) in &settings.options {
        match value {
            None => fsconfig(&fs, FsConfig::Flag { key })?,
            Some(value) => fsconfig(&fs, FsConfig::String { key, value })?,
        }
    }
    fsconfig(&fs, create)?;
    let dir = dir()?;
    let mount = fsmount(&fs, FsmountFlags::FSMOUNT_CLOEXEC, settings.attr)?;
    move_mount(
        &mount,
        "",
        &dir,
        "",
        MoveMountFlags::MOVE_MOUNT_F_EMPTY_PATH | MoveMountFlags::MOVE_MOUNT_T_EMPTY_PATH,
    )
}

/// Unmounts each mount, and returns the errors of those that could not be unmounted.
pub(crate) fn unmount_each(mounts: &[ResourceMount]) -> Vec<Error> {
    let unmounted = mounts.iter().map(|mount| unmount(mount, MntFlags::UMOUNT_NOFOLLOW));
    unmounted.filter_map(Result::err).collect()
}

fn unmount(mount: &ResourceMount, flags: MntFlags) -> Result<(), Error> {
    let failed = |errno: i32| Error::Unmount {
        resource: mount.source.clone(),
        mount_point: mount.point.clone(),
        source: std::io::Error::from_raw_os_error(errno),
    };
    let os = |errno: OsErrno| failed(errno as i32);
    #[cfg(test)]
    if fake::unmount(mount.id) {
        return Ok(());
    }
    if mount_id_at(&mount.point).map_err(os)? != mount.id {
        return Err(failed(truenas_zfs_ioctl::Errno::EBUSY.0));
    }
    umount2(mount.point.as_path(), flags).map_err(os)
}
