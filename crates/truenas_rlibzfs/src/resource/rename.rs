// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_ros::mount::MntFlags;
use truenas_zfs_ioctl::{Ioc, ObjsetMask, ObjsetStatsArgs, RenameArgs};

use super::mount::not_mounted;
use super::name::{check_name, check_new_name};
use super::{ResourceRefusal, ZfsType, kind_of, pool_of, resource_refused};
use crate::error::Error;
use crate::props::ZfsTypes;
use crate::zfs::Zfs;

/// What [`Zfs::rename_resource`] renames, and how its mounts move.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenameResourceArgs<'a> {
    /// The filesystem or volume, by its full name.
    pub resource: &'a str,
    /// Its new full name, in the same pool and not beneath itself.
    pub to: &'a str,
    /// Whether the missing ancestors of the new name are created first, as filesystems with no properties of their
    /// own, as `zfs rename -p` creates them, and mounted before the tree is mounted again.
    pub parents: bool,
    /// Whether each mount is left where it is, and nothing is mounted, as `zfs rename -u` leaves them.
    pub no_unmount: bool,
    /// Whether the mounts are unmounted with `MNT_FORCE`, as `zfs rename -f` unmounts them. ZFS on Linux ignores the
    /// flag, so a busy mount stays.
    pub force_unmount: bool,
}

impl Zfs {
    /// Renames a filesystem or volume, with its children and snapshots, which can move it under another filesystem
    /// of its pool (`ZFS_IOC_RENAME`), as `zfs rename` renames it.
    ///
    /// The mounts of a filesystem and of each filesystem beneath it are unmounted first, deepest mount point first.
    /// Once it is renamed, the old mount point of each that took it from its parent or had the default is removed,
    /// and each that was mounted is mounted again at its new mount point, shallowest first, as `zfs_rename` moves
    /// them through its changelist (`lib/libzfs/libzfs_dataset.c`). When a mount cannot be unmounted, or the rename
    /// fails, what was unmounted is mounted again. A filesystem whose `mountpoint` is `none` or `legacy` leaves the
    /// mounts beneath it where they are, as with [`RenameResourceArgs::no_unmount`]. The clones of its snapshots
    /// elsewhere and the snapshots mounted elsewhere stay mounted, since no mount point of theirs moves, and the
    /// kernel shows each mount by its new name.
    ///
    /// The kernel refuses with `EACCES` to move an encrypted resource out of its encryption root, and with
    /// `ENAMETOOLONG` to nest a resource beneath it too deep.
    ///
    /// It logs `zfs rename` with its flags to the pool's history once renamed, before mounting.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] for a name that is not a filesystem's or volume's, a pool's root, the same name, a
    /// new name in another pool, beneath itself or taken, a new parent that is missing without
    /// [`RenameResourceArgs::parents`] or is not a filesystem, and an unmount forced while the mounts are left,
    /// before anything is changed. [`Error::Unmount`] for a mount that could not be unmounted, with nothing renamed.
    /// [`Error::Ioctl`] for the reads, a created ancestor and the rename. [`Error::NotMounted`] when it was renamed
    /// but a filesystem could not be mounted, and [`Error::HistoryNotLogged`] when all of it was done but the line
    /// could not be logged.
    pub fn rename_resource(&self, args: &RenameResourceArgs<'_>) -> Result<(), Error> {
        let (from, to) = (args.resource, args.to);
        let types = ZfsTypes::FILESYSTEM.union(ZfsTypes::VOLUME);
        check_name(from, types, false)?;
        if from == to {
            return Err(resource_refused(to, ResourceRefusal::SameName));
        }
        check_new_name(to, types)?;
        if !from.contains('/') {
            return Err(resource_refused(from, ResourceRefusal::IsPool));
        }
        if pool_of(to) != pool_of(from) {
            return Err(resource_refused(to, ResourceRefusal::OtherPool(from.to_owned())));
        }
        if to.strip_prefix(from).is_some_and(|rest| rest.starts_with('/')) {
            return Err(resource_refused(to, ResourceRefusal::BeneathItself(from.to_owned())));
        }
        if args.no_unmount && args.force_unmount {
            return Err(resource_refused(from, ResourceRefusal::ForcedButLeftMounted));
        }
        let found = self.device().objset_stats(&ObjsetStatsArgs {
            name: from,
            want: ObjsetMask::empty(),
        })?;
        let (kind, _) = kind_of(Ioc::ObjsetStats, from, &found.stats)?;
        let Some((_, missing)) = self.placement(to, kind, args.parents)? else {
            return Err(resource_refused(to, ResourceRefusal::Exists));
        };
        let list = match kind {
            ZfsType::Filesystem if !args.no_unmount => self.rename_changelist(from)?,
            _ => None,
        };
        self.create_missing(&missing)?;
        let mut flags = MntFlags::UMOUNT_NOFOLLOW;
        if args.force_unmount {
            flags |= MntFlags::MNT_FORCE;
        }
        if let Some(list) = &list {
            self.unmount_changelist(list, flags)?;
        }
        if let Err(e) = self.device().rename(&RenameArgs {
            from,
            to,
            recursive: false,
            no_unmount: false,
        }) {
            if let Some(list) = &list {
                let _ = self.remount_changelist(list, false);
            }
            return Err(e.into());
        }
        let logged = self.log(|| {
            let force = if args.force_unmount { "-f " } else { "" };
            let left = if args.no_unmount { "-u " } else { "" };
            let parents = if args.parents { "-p " } else { "" };
            format!("zfs rename {force}{left}{parents}{from} -> {to}")
        });
        if !args.no_unmount {
            self.mount_created(&missing).map_err(|e| not_mounted(to, e))?;
        }
        if let Some(list) = list {
            self.remount_changelist(&list.renamed(from, to), true)?;
        }
        logged
    }
}

#[cfg(test)]
mod tests;
