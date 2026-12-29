// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::push_name;
use crate::kernel::ioc::Ioc;

/// What [`ZfsDevice::rollback`] rolls back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RollbackArgs<'a> {
    /// The filesystem or volume.
    pub dataset: &'a str,
    /// The snapshot it is expected to roll back to, which must be its latest. Without one it rolls back to whatever
    /// its latest snapshot is.
    pub target: Option<&'a str>,
}

impl ZfsDevice {
    /// Rolls a filesystem or volume back to its latest snapshot (`ZFS_IOC_ROLLBACK`). A mounted filesystem or an
    /// open volume is suspended for the rollback and resumed after it (`zfs_ioc_rollback`,
    /// `module/zfs/zfs_ioctl.c`).
    ///
    /// Returns the full name of the snapshot rolled back to.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when the dataset does not exist, `ESRCH` when it has no snapshot or the target
    /// is not one of its own, `EEXIST` when snapshots or bookmarks are newer than the target, `EAGAIN` for a
    /// snapshot taken in the open transaction group, `EINVAL` for a snapshot named as the dataset, and `EPERM`
    /// without the permission (`dsl_dataset_rollback_check`, `module/zfs/dsl_dataset.c`).
    pub fn rollback(&self, args: &RollbackArgs<'_>) -> Result<String, Error> {
        let ioc = Ioc::Rollback;
        let mut list = NvList::new();
        if let Some(target) = args.target {
            push_name(&mut list, "target", target)?;
        }
        let out = self.kernel.new_style(ioc, args.dataset, &list)?;
        out.lookup::<&str>("target")
            .map(str::to_owned)
            .map_err(|_| Error::BadReply {
                ioc,
                what: "no UTF-8 target",
            })
    }
}

#[cfg(test)]
mod tests;
