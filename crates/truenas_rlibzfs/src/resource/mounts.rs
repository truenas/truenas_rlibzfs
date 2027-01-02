// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use truenas_ros::AT_FDCWD;
use truenas_ros::errno::Errno;
use truenas_ros::mount::{
    Atime, LSMT_ROOT, MountAttr, MountSetattr, SbFlags, Statmount, StatmountMask, listmount, mount_setattr, statmount,
};
use truenas_ros::sync_fs::{AtFlags, OFlag, OpenHow, ResolveFlag, StatxMask, openat2, statx};

use super::pool_of;
use crate::error::Error;
use crate::props::{ZfsProp, ZfsPropSet};

#[cfg(any(test, feature = "__fuzz"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod fake;
#[cfg(test)]
mod tests;

/// For each property that `get_numeric_property` (`lib/libzfs/libzfs_dataset.c`) takes from a mount, the option
/// that turns it on and the one that turns it off (`include/sys/mntent.h`).
pub(crate) const MOUNT_OPTIONS: [(ZfsProp, &str, &str); 8] = [
    (ZfsProp::Atime, "atime", "noatime"),
    (ZfsProp::Relatime, "relatime", "norelatime"),
    (ZfsProp::Devices, "dev", "nodev"),
    (ZfsProp::Exec, "exec", "noexec"),
    (ZfsProp::Readonly, "ro", "rw"),
    (ZfsProp::Setuid, "suid", "nosuid"),
    (ZfsProp::Xattr, "xattr", "noxattr"),
    (ZfsProp::Nbmand, "mand", "nomand"),
];

pub(crate) const ZFS_SUPER_MAGIC: u32 = 0x2fc1_2fc1;

/// The mounts that listmount gave, oldest first (`listmnt_next`, `fs/namespace.c`), the superblock of each mount of
/// ZFS, and the name that each superblock showed when it was last asked. The first mount of a name is the one
/// `libzfs_mnttab_find` (`lib/libzfs/libzfs_dataset.c`) finds.
///
/// A mount's superblock never changes, but its name can. ZFS names a mount after its dataset when asked
/// (`zpl_show_devname`, `module/os/linux/zfs/zpl_super.c`), so a rename changes the name with no mount event. Every
/// mount of a dataset shows the same name, because mounting a dataset again reuses its superblock (`zpl_test_super`).
/// A rename keeps a dataset in its pool and a snapshot a snapshot (`zfs_ioc_rename` in `module/zfs/zfs_ioctl.c`, and
/// `dsl_dir_rename_check` in `module/zfs/dsl_dir.c`), so only the superblocks of a name's [`family`] can take it.
#[derive(Debug, Default)]
pub(crate) struct MountTable {
    ids: Vec<u64>,
    /// `None` for a mount of another filesystem.
    supers: HashMap<u64, Option<Superblock>>,
    /// Each name with the mount that was asked for it.
    names: HashMap<Superblock, (u64, String)>,
    /// The first mount of each name among the oldest `scanned` mounts.
    first: HashMap<String, (u64, Superblock)>,
    scanned: usize,
}

type Superblock = (u32, u32);

impl MountTable {
    /// Lists the mounts, and forgets those that are gone. Mount IDs are never reused, but the device number of a
    /// superblock is once its last mount went, so a name goes with the mount that was asked for it.
    fn check(&mut self) -> Result<(), Error> {
        let ids = list()?;
        if !ids.starts_with(&self.ids) {
            let listed = |id: &u64| ids.binary_search(id).is_ok();
            self.supers.retain(|id, _| listed(id));
            self.names.retain(|_, (id, _)| listed(id));
            self.scan_again();
        }
        self.ids = ids;
        Ok(())
    }

    fn scan_again(&mut self) {
        self.first.clear();
        self.scanned = 0;
    }

    /// Asks each superblock that can have taken `name` for its name again, and forgets the names that changed.
    fn refresh(&mut self, name: &str) -> Result<(), Error> {
        let mut changed = Vec::new();
        for (&superblock, (id, shown)) in &self.names {
            if family(shown) != family(name) {
                continue;
            }
            let now = present(*id, StatmountMask::SB_SOURCE)?.and_then(|mount| mount.source);
            if now.as_ref() != Some(shown) {
                changed.push(superblock);
            }
        }
        if !changed.is_empty() {
            for superblock in &changed {
                self.names.remove(superblock);
            }
            self.scan_again();
        }
        Ok(())
    }

    fn first_mount(&mut self, name: &str) -> Result<Option<(u64, Superblock)>, Error> {
        while !self.first.contains_key(name)
            && let Some(&id) = self.ids.get(self.scanned)
        {
            if let Some(superblock) = self.superblock(id)?
                && let Some(shown) = self.name(superblock, id)?
            {
                self.first.entry(shown).or_insert((id, superblock));
            }
            self.scanned += 1;
        }
        Ok(self.first.get(name).copied())
    }

    /// The superblock of a mount of ZFS, or `None` for a mount of another filesystem or one that is gone.
    fn superblock(&mut self, id: u64) -> Result<Option<Superblock>, Error> {
        if let Some(&superblock) = self.supers.get(&id) {
            return Ok(superblock);
        }
        let Some(mount) = present(id, StatmountMask::SB_BASIC | StatmountMask::SB_SOURCE)? else {
            return Ok(None);
        };
        let superblock = mount.superblock.ok_or_else(unsupported)?;
        if let Some(superblock) = superblock {
            let name = mount.source.ok_or_else(unsupported)?;
            self.names.entry(superblock).or_insert((id, name));
        }
        self.supers.insert(id, superblock);
        Ok(superblock)
    }

    /// The name of a superblock, which its mount `id` is asked for unless it is known, or `None` when that is gone.
    fn name(&mut self, superblock: Superblock, id: u64) -> Result<Option<String>, Error> {
        if let Some((_, name)) = self.names.get(&superblock) {
            return Ok(Some(name.clone()));
        }
        let Some(mount) = present(id, StatmountMask::SB_SOURCE)? else {
            return Ok(None);
        };
        let name = mount.source.ok_or_else(unsupported)?;
        self.names.insert(superblock, (id, name.clone()));
        Ok(Some(name))
    }

    fn zfs_mounts(&mut self) -> Result<Vec<(u64, Superblock)>, Error> {
        let mut found = Vec::new();
        for at in 0..self.ids.len() {
            let id = self.ids[at];
            found.extend(self.superblock(id)?.map(|superblock| (id, superblock)));
        }
        Ok(found)
    }
}

/// A call's or walk's use of its handle's [`MountTable`], which it takes on its first need and hands back when it
/// drops, so that no lock is held while it reads and a read made meanwhile reads the mount table itself.
#[derive(Debug)]
pub(crate) struct MountLookup<'a> {
    slot: &'a Mutex<MountTable>,
    table: Option<MountTable>,
    fresh: Fresh,
}

#[derive(Debug, Default)]
struct Fresh {
    all: bool,
    families: Vec<(String, bool)>,
}

impl Fresh {
    fn covers(&self, name: &str) -> bool {
        let (pool, snapshot) = family(name);
        self.all || self.families.iter().any(|(p, s)| p == pool && *s == snapshot)
    }

    fn add(&mut self, name: &str) {
        if !self.covers(name) {
            let (pool, snapshot) = family(name);
            self.families.push((pool.to_owned(), snapshot));
        }
    }
}

fn family(name: &str) -> (&str, bool) {
    (pool_of(name), name.contains('@'))
}

impl<'a> MountLookup<'a> {
    pub(crate) fn new(slot: &'a Mutex<MountTable>) -> Self {
        Self {
            slot,
            table: None,
            fresh: Fresh::default(),
        }
    }

    pub(crate) fn options(&mut self, name: &str, parts: StatmountMask) -> Result<Option<ShownOptions>, Error> {
        let Some((_, mount)) = self.first_mount(name, parts)? else {
            return Ok(None);
        };
        if parts.contains(StatmountMask::OPT_ARRAY) && mount.options.zfs.is_none() {
            return Err(unsupported());
        }
        Ok(Some(mount.options))
    }

    pub(crate) fn point(&mut self, name: &str) -> Result<Option<PathBuf>, Error> {
        let first = self.first_mount(name, StatmountMask::MNT_POINT)?;
        Ok(first.and_then(|(_, mount)| mount.point))
    }

    /// Each mount of the resources named, oldest first.
    pub(crate) fn mounts_of<'n>(
        &mut self,
        names: impl IntoIterator<Item = &'n str>,
    ) -> Result<Vec<ResourceMount>, Error> {
        let mut named = HashMap::new();
        for name in names {
            if let Some((superblock, _)) = self.first_mount(name, StatmountMask::empty())? {
                named.insert(superblock, name);
            }
        }
        if named.is_empty() {
            return Ok(Vec::new());
        }
        let mut found = Vec::new();
        for (id, superblock) in self.table()?.0.zfs_mounts()? {
            if let Some(name) = named.get(&superblock) {
                found.extend(resource_mount(id, |source| source == *name)?);
            }
        }
        Ok(found)
    }

    /// Each mount of the pool's resources for which `wanted` holds, oldest first.
    pub(crate) fn mounts_in(&mut self, pool: &str, wanted: impl Fn(&str) -> bool) -> Result<Vec<ResourceMount>, Error> {
        let (table, _) = self.table()?;
        let mut found = Vec::new();
        for (id, superblock) in table.zfs_mounts()? {
            if table
                .names
                .get(&superblock)
                .is_none_or(|(_, name)| pool_of(name) == pool)
            {
                found.extend(resource_mount(id, &wanted)?);
            }
        }
        Ok(found)
    }

    fn table(&mut self) -> Result<(&mut MountTable, &mut Fresh), Error> {
        let table = match self.table {
            Some(ref mut table) => table,
            None => {
                let mut table = std::mem::take(&mut *self.slot.lock().unwrap_or_else(PoisonError::into_inner));
                table.check()?;
                self.fresh.all = table.names.is_empty();
                self.table.insert(table)
            }
        };
        Ok((table, &mut self.fresh))
    }

    fn first_mount(&mut self, name: &str, parts: StatmountMask) -> Result<Option<(Superblock, Mount)>, Error> {
        let listed = self.table.is_none();
        let (table, fresh) = self.table()?;
        let mut retried = false;
        loop {
            match table.first_mount(name)? {
                None if retried || fresh.covers(name) => return Ok(None),
                None => {}
                Some((id, superblock)) => match present(id, StatmountMask::SB_SOURCE | parts)? {
                    Some(mount) if mount.source.as_deref() == Some(name) => return Ok(Some((superblock, mount))),
                    _ if retried => return Ok(None),
                    _ => {}
                },
            }
            if !listed {
                table.check()?;
            }
            table.refresh(name)?;
            fresh.add(name);
            retried = true;
        }
    }
}

impl Drop for MountLookup<'_> {
    fn drop(&mut self) {
        if let Some(table) = self.table.take() {
            *self.slot.lock().unwrap_or_else(PoisonError::into_inner) = table;
        }
    }
}

#[derive(Debug, Default)]
struct Mount {
    source: Option<String>,
    /// `Some(None)` for a mount of another filesystem.
    superblock: Option<Option<Superblock>>,
    point: Option<PathBuf>,
    options: ShownOptions,
}

impl From<Statmount> for Mount {
    fn from(mount: Statmount) -> Self {
        let device = mount.sb_dev_major.zip(mount.sb_dev_minor);
        Self {
            source: mount.sb_source,
            superblock: mount
                .sb_magic
                .map(|magic| device.filter(|_| magic == u64::from(ZFS_SUPER_MAGIC))),
            point: mount.mnt_point.filter(|point| point != Path::new("")),
            options: ShownOptions {
                attr: mount.mnt_attr,
                sb: mount.sb_flags,
                zfs: mount.opt_array,
            },
        }
    }
}

/// A mount of a resource, which `source` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResourceMount {
    pub(crate) id: u64,
    pub(crate) point: PathBuf,
    pub(crate) source: String,
}

impl ResourceMount {
    /// Whether it is a snapshot in `.zfs/snapshot`, where the kernel mounts it on use (`zfsctl_snapshot_mount`,
    /// `module/os/linux/zfs/zfs_ctldir.c`). It goes with the mount of its filesystem.
    pub(crate) fn in_snapdir(&self) -> bool {
        let dir = self.point.parent();
        self.source.contains('@') && dir.is_some_and(|dir| dir.ends_with(".zfs/snapshot"))
    }
}

/// The mount points for which a call refuses what it would otherwise unmount.
pub(crate) fn points_in_the_way(mounts: &[ResourceMount]) -> Vec<PathBuf> {
    let in_the_way = mounts.iter().filter(|mount| !mount.in_snapdir());
    in_the_way.map(|mount| mount.point.clone()).collect()
}

fn resource_mount(id: u64, wanted: impl Fn(&str) -> bool) -> Result<Option<ResourceMount>, Error> {
    let Some(mount) = present(id, StatmountMask::SB_SOURCE | StatmountMask::MNT_POINT)? else {
        return Ok(None);
    };
    let source = mount.source.ok_or_else(unsupported)?;
    let point = mount.point.filter(|_| wanted(&source));
    Ok(point.map(|point| ResourceMount { id, point, source }))
}

fn list() -> Result<Vec<u64>, Error> {
    #[cfg(test)]
    if let Some(ids) = fake::list() {
        return ids.map_err(mounts_error);
    }
    listmount(LSMT_ROOT, false).map_err(mounts_error)
}

fn stat(id: u64, mask: StatmountMask) -> Result<Mount, Errno> {
    #[cfg(test)]
    if let Some(mount) = fake::stat(id, mask) {
        return mount;
    }
    statmount(id, mask).map(Mount::from)
}

fn present(id: u64, mask: StatmountMask) -> Result<Option<Mount>, Error> {
    match stat(id, mask) {
        Ok(mount) => Ok(Some(mount)),
        Err(Errno::ENOENT) => Ok(None),
        Err(e) => Err(mounts_error(e)),
    }
}

pub(crate) fn mounts_error(errno: Errno) -> Error {
    Error::Mounts(errno.into())
}

pub(crate) fn path_how() -> OpenHow {
    OpenHow::new()
        .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS)
}

/// The ID of the mount that `point` is in. Nothing is opened, because a process that another thread starts meanwhile
/// has a copy of each descriptor until it runs its program, and that would keep the mount busy.
pub(crate) fn mount_id_at(point: &Path) -> Result<u64, Errno> {
    let flags = AtFlags::AT_SYMLINK_NOFOLLOW | AtFlags::AT_NO_AUTOMOUNT;
    Ok(statx(AT_FDCWD, point, flags, StatxMask::MNT_ID_UNIQUE)?.mnt_id())
}

fn unsupported() -> Error {
    Error::Mounts(std::io::Error::from(std::io::ErrorKind::Unsupported))
}

/// The options of a mount that the properties of [`MOUNT_OPTIONS`] are checked against, which libzfs finds by name
/// in the text the kernel writes for a mount (`show_vfsmnt`, `fs/proc_namespace.c`). That text has `ro` when the mount
/// or its superblock is read-only and `rw` otherwise, then `nosuid`, `nodev`, `noexec`, and `noatime` or `relatime`
/// from the mount's attributes, then the options of ZFS (`zpl_show_options`, `module/os/linux/zfs/zpl_super.c`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ShownOptions {
    attr: Option<MountAttr>,
    sb: Option<SbFlags>,
    zfs: Option<Vec<String>>,
}

impl ShownOptions {
    fn shows(&self, name: &str) -> bool {
        let attr = |flag: MountAttr| self.attr.is_some_and(|attr| attr.contains(flag));
        let atime = |policy: Atime| {
            self.attr
                .is_some_and(|attr| Atime::try_from((attr & MountAttr::__ATIME).bits()) == Ok(policy))
        };
        let readonly = attr(MountAttr::RDONLY) || self.sb.is_some_and(|sb| sb.contains(SbFlags::RDONLY));
        let kernel = match name {
            "ro" => readonly,
            "rw" => self.attr.is_some() && self.sb.is_some() && !readonly,
            "nosuid" => attr(MountAttr::NOSUID),
            "nodev" => attr(MountAttr::NODEV),
            "noexec" => attr(MountAttr::NOEXEC),
            "noatime" => atime(Atime::Noatime),
            "relatime" => atime(Atime::Relatime),
            _ => false,
        };
        kernel
            || self.zfs.iter().flatten().any(|option| {
                option
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
            })
    }

    pub(crate) fn overrides(&self, prop: ZfsProp, value: u64) -> Option<u64> {
        let &(_, on, off) = MOUNT_OPTIONS.iter().find(|(option, ..)| *option == prop)?;
        if value == 0 && self.shows(on) {
            Some(1)
        } else if value != 0 && self.shows(off) {
            Some(0)
        } else {
            None
        }
    }
}

pub(crate) fn mount_parts(prop: ZfsProp) -> Option<StatmountMask> {
    match prop {
        ZfsProp::Mounted => Some(StatmountMask::empty()),
        ZfsProp::Atime | ZfsProp::Relatime | ZfsProp::Devices | ZfsProp::Exec | ZfsProp::Setuid => {
            Some(StatmountMask::MNT_BASIC)
        }
        ZfsProp::Readonly => Some(StatmountMask::MNT_BASIC | StatmountMask::SB_BASIC),
        ZfsProp::Xattr => Some(StatmountMask::OPT_ARRAY),
        _ => None,
    }
}

pub(crate) fn parts_for(props: ZfsPropSet) -> StatmountMask {
    props
        .iter()
        .filter_map(mount_parts)
        .fold(StatmountMask::empty(), |all, parts| all | parts)
}

/// Changes the flags of mounts, as `zfs_mount_setattr` does (`lib/libzfs/os/linux/libzfs_mount_os.c`). Each mount is
/// opened by its path and changed through that descriptor only when the descriptor is on the same mount, so a mount
/// that another one covers keeps its flags.
pub(crate) fn set_mount_flags(mounts: &[ResourceMount], attr: &MountSetattr<'_>) -> Result<(), Error> {
    for mount in mounts {
        set_flags(mount.id, &mount.point, attr).map_err(|errno| Error::MountFlags {
            mount_point: mount.point.clone(),
            source: errno.into(),
        })?;
    }
    Ok(())
}

fn set_flags(id: u64, point: &Path, attr: &MountSetattr<'_>) -> Result<(), Errno> {
    let fd = openat2(AT_FDCWD, point, path_how())?;
    if statx(fd.as_fd(), "", AtFlags::AT_EMPTY_PATH, StatxMask::MNT_ID_UNIQUE)?.mnt_id() != id {
        return Ok(());
    }
    mount_setattr(fd.as_fd(), "", AtFlags::AT_EMPTY_PATH, attr)
}
