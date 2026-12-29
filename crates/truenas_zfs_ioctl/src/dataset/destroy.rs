// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

/// What [`ZfsDevice::destroy`] destroys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DestroyArgs<'a> {
    /// The filesystem, volume or snapshot.
    pub name: &'a str,
    /// For a snapshot with holds or clones, whether to mark it to be destroyed once the last of them goes, as
    /// `zfs destroy -d` does, rather than fail.
    pub defer: bool,
}

impl ZfsDevice {
    /// Destroys a filesystem, volume or snapshot (`ZFS_IOC_DESTROY`). The kernel unmounts a snapshot from
    /// `.zfs/snapshot` first, and destroys the hidden `%recv` child that an interrupted receive leaves with its
    /// parent, but it unmounts no filesystem and destroys no other child or snapshot (`zfs_ioc_destroy`,
    /// `module/zfs/zfs_ioctl.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when nothing has the name, `EBUSY` for a mounted filesystem, an open volume, a
    /// dataset with snapshots or a held snapshot, `EEXIST` for a dataset with children or a snapshot with clones
    /// (`dsl_destroy_head_check_impl` and `dsl_destroy_snapshot_check_impl`, `module/zfs/dsl_destroy.c`), and `EPERM`
    /// without the permission.
    pub fn destroy(&self, args: &DestroyArgs<'_>) -> Result<(), Error> {
        let mut input = ZfsCmd::named(args.name)?;
        input.set_defer_destroy(args.defer);
        self.legacy(Ioc::Destroy, &input, &[]).map(drop)
    }
}

#[cfg(test)]
mod tests;
