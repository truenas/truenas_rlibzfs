// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::{set_value, string};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

/// The size of a `zfs_useracct_t` (`include/sys/zfs_ioctl.h`).
pub(crate) const USERACCT_LEN: usize = 272;
pub(crate) const DOMAIN_LEN: usize = 256;
/// The most records the kernel copies out at once (`zfs_ioc_userspace_many`, `module/zfs/zfs_ioctl.c`).
const BATCH: usize = 1000;

/// What a user, group or project uses of a filesystem, or the limit it has (`zfs_useracct_t`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserAccount {
    /// The SMB domain of a SID, empty for a POSIX ID.
    pub domain: String,
    /// The ID, or the RID within the domain.
    pub rid: u32,
    /// The bytes or objects used, or the limit.
    pub space: u64,
}

/// What [`ZfsDevice::userspace`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserspaceArgs<'a> {
    /// The filesystem or snapshot.
    pub name: &'a str,
    /// What to read, a `zfs_userquota_prop_t` (`include/sys/fs/zfs.h`).
    pub quota_type: u64,
    /// Where to go on from, which the last batch gave, or 0 to start.
    pub cookie: u64,
}

/// One batch of [`ZfsDevice::userspace`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserspaceBatch {
    /// The records, none at the end of the list.
    pub accounts: Vec<UserAccount>,
    /// Where the next batch starts.
    pub cookie: u64,
}

/// What [`ZfsDevice::userspace_one`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserspaceOneArgs<'a> {
    /// The filesystem or snapshot.
    pub name: &'a str,
    /// What to read, a `zfs_userquota_prop_t` (`include/sys/fs/zfs.h`).
    pub quota_type: u64,
    /// The SMB domain of a SID, empty for a POSIX ID.
    pub domain: &'a str,
    /// The ID, or the RID within the domain.
    pub rid: u32,
}

impl ZfsDevice {
    /// Reads the next batch of what users, groups or projects use of a filesystem or snapshot, or of their limits
    /// (`ZFS_IOC_USERSPACE_MANY`), as `zfs_userspace` reads them (`lib/libzfs/libzfs_dataset.c`). An empty batch
    /// ends the list.
    ///
    /// # Errors
    ///
    /// [`Error::BadName`] when the name does not fit the kernel's name buffer. [`Error::Failed`] with the kernel's
    /// error, such as `ENOTSUP` for the object or project figures of a filesystem without the feature they need,
    /// `EINVAL` for a volume or a type out of range, `EBUSY` while the filesystem is being unmounted, and `EACCES`
    /// for an encrypted one whose key is not loaded. [`Error::BadReply`] for a batch the kernel reports longer
    /// than the buffer, or not a whole number of records.
    pub fn userspace(&self, args: &UserspaceArgs<'_>) -> Result<UserspaceBatch, Error> {
        let ioc = Ioc::UserspaceMany;
        let mut input = ZfsCmd::named(args.name)?;
        input.zc_objset_type = args.quota_type;
        input.zc_cookie = args.cookie;
        let mut dst = vec![0; BATCH * USERACCT_LEN];
        let (out, result) = self.kernel.call_once(ioc, &input, &[], &mut dst);
        result.map_err(|errno| Error::from_errno(ioc, errno))?;
        let filled = usize::try_from(out.zc_nvlist_dst_size)
            .ok()
            .filter(|&filled| filled <= dst.len() && filled % USERACCT_LEN == 0)
            .ok_or(Error::BadReply {
                ioc,
                what: "a batch of user accounts that is not a whole number of records within the buffer",
            })?;
        let accounts = dst[..filled]
            .as_chunks::<USERACCT_LEN>()
            .0
            .iter()
            .map(|record| {
                Ok(UserAccount {
                    domain: string(ioc, &record[..DOMAIN_LEN])?,
                    rid: u32::from_ne_bytes(record[DOMAIN_LEN..DOMAIN_LEN + 4].try_into().expect("four bytes")),
                    space: u64::from_ne_bytes(record[DOMAIN_LEN + 8..].try_into().expect("eight bytes")),
                })
            })
            .collect::<Result<_, Error>>()?;
        Ok(UserspaceBatch {
            accounts,
            cookie: out.zc_cookie,
        })
    }

    /// Reads what one user, group or project uses of a filesystem or snapshot, or its limit
    /// (`ZFS_IOC_USERSPACE_ONE`), which is 0 when it has none. A user needs no permission to read the figures of their
    /// own user ID and groups (`zfs_secpolicy_userspace_one`, `module/zfs/zfs_ioctl.c`).
    ///
    /// # Errors
    ///
    /// [`Error::BadName`] when the name or the domain does not fit the kernel's buffer for it. [`Error::Failed`] with
    /// the kernel's error, as for [`ZfsDevice::userspace`], but also `EPERM` for the figure of another ID without the
    /// permission to read it, `ENOENT` for a domain that no ID in the filesystem has, and `EINVAL` for project ID
    /// 4294967295 (`zfs_userspace_one`, `module/zfs/zfs_quota.c`).
    pub fn userspace_one(&self, args: &UserspaceOneArgs<'_>) -> Result<u64, Error> {
        let mut input = ZfsCmd::named(args.name)?;
        input.zc_objset_type = args.quota_type;
        set_value(&mut input, args.domain)?;
        input.zc_guid = u64::from(args.rid);
        Ok(self.legacy(Ioc::UserspaceOne, &input, &[])?.zc_cookie)
    }
}

#[cfg(test)]
mod tests;
