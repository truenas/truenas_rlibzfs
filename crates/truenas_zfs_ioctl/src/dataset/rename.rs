// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use crate::device::ZfsDevice;
use crate::error::{Errno, Error};
use crate::kernel::call::{set_value, string};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

/// What [`ZfsDevice::rename`] renames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenameArgs<'a> {
    /// The dataset or snapshot.
    pub from: &'a str,
    /// Its new full name, which for a snapshot names the same dataset.
    pub to: &'a str,
    /// For a snapshot, whether to rename the snapshot of that name of each descendant too, as `zfs rename -r` does.
    pub recursive: bool,
    /// For a snapshot, whether to leave its mounts under `.zfs/snapshot` in place, which the kernel otherwise
    /// unmounts first.
    pub no_unmount: bool,
}

impl ZfsDevice {
    /// Renames a dataset or snapshot (`ZFS_IOC_RENAME`). A dataset can move under another parent of its pool, and its
    /// descendants and snapshots move with it, but the kernel unmounts and mounts nothing, so a mounted filesystem
    /// stays mounted where it was (`dsl_dir_rename`, `module/zfs/dsl_dir.c`). A snapshot is unmounted from
    /// `.zfs/snapshot` first unless [`RenameArgs::no_unmount`] (`zfs_ioc_rename`, `module/zfs/zfs_ioctl.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when nothing has the name, `EEXIST` when the new name is taken, `EXDEV` for a
    /// snapshot renamed to another dataset's or a dataset moved to another pool, `EINVAL` for a name with `%`, and
    /// `EPERM` without the permission.
    pub fn rename(&self, args: &RenameArgs<'_>) -> Result<(), Error> {
        let mut input = ZfsCmd::named(args.from)?;
        set_value(&mut input, args.to)?;
        input.zc_cookie = u64::from(args.recursive) | u64::from(args.no_unmount) << 1;
        self.legacy(Ioc::Rename, &input, &[]).map(drop)
    }

    /// Promotes a clone, which takes over the snapshots of its origin up to the one it was cloned from, so that the
    /// origin becomes its clone (`ZFS_IOC_PROMOTE`). The kernel unmounts the origin's snapshots from
    /// `.zfs/snapshot` first (`zfs_ioc_promote`, `module/zfs/zfs_ioctl.c`).
    ///
    /// # Errors
    ///
    /// [`Error::PromoteConflict`] when a snapshot of the clone has the name of one it would take over.
    /// [`Error::Failed`] with `EINVAL` for a dataset that is not a clone, `ENOENT` when nothing has the name, and
    /// `EPERM` without the permission.
    pub fn promote(&self, name: &str) -> Result<(), Error> {
        let ioc = Ioc::Promote;
        let input = ZfsCmd::named(name)?;
        let (out, result) = self.kernel.call_keeping_cmd(ioc, &input, &[], &mut Vec::new());
        match result {
            Ok(()) => Ok(()),
            Err(Errno::EEXIST) => match string(ioc, &out.zc_string)? {
                snapshot if snapshot.is_empty() => Err(Error::from_errno(ioc, Errno::EEXIST)),
                snapshot => Err(Error::PromoteConflict { snapshot }),
            },
            Err(errno) => Err(Error::from_errno(ioc, errno)),
        }
    }
}

#[cfg(test)]
mod tests;
