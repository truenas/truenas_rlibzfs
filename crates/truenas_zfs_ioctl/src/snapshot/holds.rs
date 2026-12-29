// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};

use truenas_nvpair::{NvList, NvValue};

use crate::device::ZfsDevice;
use crate::error::{Error, error_list};
use crate::kernel::ioc::Ioc;
use crate::kernel::sys::Device;
use crate::snapshot::create::pool_of;

/// A descriptor of `/dev/zfs` of its own, which ties temporary holds to its lifetime: the kernel releases them when
/// it is closed (`zfs_onexit_fd_hold`, `module/zfs/zfs_onexit.c`). That is when its last copy closes, so a child
/// process forked while it is open keeps the holds until the child execs or exits.
#[derive(Debug)]
pub struct CleanupFd(Device);

impl AsFd for CleanupFd {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// What [`ZfsDevice::hold`] places.
#[derive(Clone, Copy, Debug, Default)]
pub struct HoldArgs<'a> {
    /// Each snapshot by its full name, with the tag of the hold, all in one pool. The kernel places one hold per
    /// snapshot from a list, so a snapshot named twice is held only with its last tag (`dsl_dataset_user_hold_check`).
    pub holds: &'a [(&'a str, &'a str)],
    /// A descriptor from [`ZfsDevice::cleanup_fd`] whose closing releases the holds.
    pub cleanup: Option<BorrowedFd<'a>>,
}

/// What [`ZfsDevice::release`] releases.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReleaseArgs<'a> {
    /// Each snapshot by its full name, with the tags of the holds to release, all in one pool. A snapshot named more
    /// than once has all its tags released, and a tag named twice is released once.
    pub holds: &'a [(&'a str, &'a [&'a str])],
}

fn skipped(ioc: Ioc, list: &NvList) -> Result<Vec<String>, Error> {
    Ok(error_list(ioc, list)?.0.into_iter().map(|(name, _)| name).collect())
}

impl ZfsDevice {
    /// Opens a [`CleanupFd`] for [`HoldArgs::cleanup`].
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when `/dev/zfs` cannot be opened again.
    pub fn cleanup_fd(&self) -> Result<CleanupFd, Error> {
        self.kernel.reopen().map(CleanupFd)
    }

    /// Places user holds on snapshots, which keep them from being destroyed until the holds are released
    /// (`ZFS_IOC_HOLD`; `dsl_dataset_user_hold`, `module/zfs/dsl_userhold.c`). A snapshot that does not exist is
    /// skipped, and the others are held. An empty list holds nothing and sends nothing.
    ///
    /// Returns the snapshots the kernel skipped because they do not exist.
    ///
    /// The kernel refuses a tag longer than 256 bytes, but takes one of exactly 256 and then cannot store it, and its
    /// sync thread stops at the failed `VERIFY`, so that the pool syncs nothing more until a reboot
    /// (`dsl_dataset_user_hold_check_one` and `dsl_dataset_user_hold_sync_one_impl`, `module/zfs/dsl_userhold.c`). A
    /// tag must therefore be shorter than 256 bytes, as this call does not check, and shorter than 239 for a
    /// temporary hold, which the kernel checks.
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] with a snapshot that could not be held, such as `EEXIST` for a tag it already holds,
    /// with none held. [`Error::Failed`] with `EINVAL` for an empty tag or a name that is not a snapshot's, `E2BIG` for
    /// a tag the kernel finds too long, `EBADF`
    /// for a cleanup descriptor that is not one of `/dev/zfs`, and `EPERM` without the permission.
    pub fn hold(&self, args: &HoldArgs<'_>) -> Result<Vec<String>, Error> {
        let ioc = Ioc::Hold;
        let Some((first, _)) = args.holds.first() else {
            return Ok(Vec::new());
        };
        let mut holds = NvList::new();
        for &(snapshot, tag) in args.holds {
            holds
                .push_string(snapshot, tag)
                .map_err(|_| Error::BadName(format!("{snapshot}#{tag}")))?;
        }
        let mut list = NvList::new();
        list.push("holds", NvValue::Nvlist(holds)).expect("a short name");
        if let Some(fd) = args.cleanup {
            list.push("cleanup_fd", fd.as_raw_fd()).expect("a short name");
        }
        skipped(ioc, &self.kernel.new_style(ioc, pool_of(first), &list)?)
    }

    /// Releases user holds on snapshots (`ZFS_IOC_RELEASE`; `dsl_dataset_user_release`,
    /// `module/zfs/dsl_userhold.c`). A snapshot or hold that does not exist is skipped, and the others are
    /// released. A deferred destroy of a snapshot whose last hold goes happens then. An empty list releases nothing
    /// and sends nothing.
    ///
    /// Returns what the kernel skipped because it does not exist: a snapshot by its name and a hold as
    /// `snapshot#tag`.
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] with a snapshot whose holds could not be released, with none released.
    /// [`Error::Failed`] with `EINVAL` for a name that is not a snapshot's and `EPERM` without the permission.
    pub fn release(&self, args: &ReleaseArgs<'_>) -> Result<Vec<String>, Error> {
        let ioc = Ioc::Release;
        let Some((first, _)) = args.holds.first() else {
            return Ok(Vec::new());
        };
        let mut merged: Vec<(&str, Vec<&str>)> = Vec::new();
        let mut at = HashMap::new();
        for &(snapshot, tags) in args.holds {
            let entry = *at.entry(snapshot).or_insert_with(|| {
                merged.push((snapshot, Vec::new()));
                merged.len() - 1
            });
            for &tag in tags {
                if !merged[entry].1.contains(&tag) {
                    merged[entry].1.push(tag);
                }
            }
        }
        let mut list = NvList::new();
        for (snapshot, tags) in merged {
            let mut set = NvList::new();
            for tag in tags {
                set.push(tag, NvValue::Boolean)
                    .map_err(|_| Error::BadName(format!("{snapshot}#{tag}")))?;
            }
            list.push(snapshot, NvValue::Nvlist(set))
                .map_err(|_| Error::BadName(snapshot.to_owned()))?;
        }
        skipped(ioc, &self.kernel.new_style(ioc, pool_of(first), &list)?)
    }
}

#[cfg(test)]
mod tests;
