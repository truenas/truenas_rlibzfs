// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_zfs_ioctl::{ObjsetMask, ObjsetStatsArgs, RenameArgs};

use crate::error::Error;
use crate::props::ZfsTypes;
use crate::resource::name::check_name;
use crate::resource::{ResourceRefusal, resource_refused};
use crate::zfs::Zfs;

/// What [`Zfs::rename_snapshot`] renames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenameSnapshotArgs<'a> {
    /// The snapshot, by its full name.
    pub snapshot: &'a str,
    /// Its new full name, of the same filesystem or volume.
    pub to: &'a str,
    /// Whether the snapshot of the same name of each filesystem and volume beneath it is renamed too, as
    /// `zfs rename -r` renames them, in one transaction group.
    pub recursive: bool,
    /// Whether the kernel leaves each snapshot it renames mounted in `.zfs/snapshot`, as `zfs rename -u` leaves it,
    /// rather than unmount it first.
    pub no_unmount: bool,
}

impl Zfs {
    /// Renames a snapshot (`ZFS_IOC_RENAME`), which the kernel unmounts from `.zfs/snapshot` first, unless
    /// [`RenameSnapshotArgs::no_unmount`]. The kernel
    /// renames a snapshot that does not exist without an error, so the snapshot is looked up first, as libzfs opens
    /// it. With [`RenameSnapshotArgs::recursive`], the resources beneath without a snapshot of the old name are
    /// passed over, and the call fails when one with it has a snapshot of the new name too
    /// (`dsl_dataset_rename_snapshot_check_impl`, `module/zfs/dsl_dataset.c`). Once it is renamed, it logs
    /// `zfs rename <snapshot> -> <new name>` to the pool's history, as truenas_pylibzfs words it, with `-u ` and then
    /// `-r ` before the snapshot for `no_unmount` and `recursive`.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] with [`ResourceRefusal::BadName`] for a name that is not a snapshot's, or a new
    /// name that libzfs would not give one, [`ResourceRefusal::SameName`] for the name the snapshot has already, as
    /// truenas_pylibzfs refuses it, and [`ResourceRefusal::OtherResource`] for a new name of another resource, before
    /// anything is sent. [`Error::Ioctl`] with `ENOENT` when the snapshot does not exist, `EEXIST` when the
    /// new name is taken, `ENAMETOOLONG` when the new name of a snapshot beneath is too long, and `EPERM` without the
    /// permission. [`Error::HistoryNotLogged`] when the snapshot was
    /// renamed but the line could not be logged.
    pub fn rename_snapshot(&self, args: &RenameSnapshotArgs<'_>) -> Result<(), Error> {
        check_name(args.snapshot, ZfsTypes::SNAPSHOT, false)?;
        if args.snapshot == args.to {
            return Err(resource_refused(args.to, ResourceRefusal::SameName));
        }
        check_name(args.to, ZfsTypes::SNAPSHOT, true)?;
        let resource = resource_of(args.snapshot);
        if resource_of(args.to) != resource {
            return Err(resource_refused(
                args.to,
                ResourceRefusal::OtherResource(resource.to_owned()),
            ));
        }
        self.device().objset_stats(&ObjsetStatsArgs {
            name: args.snapshot,
            want: ObjsetMask::empty(),
        })?;
        self.device().rename(&RenameArgs {
            from: args.snapshot,
            to: args.to,
            recursive: args.recursive,
            no_unmount: args.no_unmount,
        })?;
        self.log(|| {
            let left = if args.no_unmount { "-u " } else { "" };
            let recursive = if args.recursive { "-r " } else { "" };
            format!("zfs rename {left}{recursive}{} -> {}", args.snapshot, args.to)
        })
    }
}

fn resource_of(snapshot: &str) -> &str {
    snapshot.split_once('@').map_or(snapshot, |(resource, _)| resource)
}

#[cfg(test)]
mod tests;
