// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

use crate::device::ZfsDevice;
use crate::error::{Errno, Error};
use crate::kernel::call::string;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;
use crate::kernel::sys::{BOOKMARK_SIZE, zeroed};

const FIRST_COUNT: usize = 10_000;

/// A block the pool could not read, as its error log holds it (`zbookmark_phys_t`, `include/sys/zio.h`).
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ErrorBookmark {
    /// The object number of the dataset, or 0 for the pool's own metadata.
    pub objset: u64,
    /// The object's number within the dataset.
    pub object: u64,
    /// The level of the block in the object's tree of indirect blocks.
    pub level: i64,
    /// The block's number at its level.
    pub blkid: u64,
}

impl ZfsDevice {
    /// The blocks in a pool's error log, in the order the kernel copies them out (`ZFS_IOC_ERROR_LOG`). A buffer
    /// too small for the log is read again into one twice its size, as `zpool_get_errlog` does
    /// (`lib/libzfs/libzfs_pool.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EACCES` unless the caller has `CAP_SYS_ADMIN` (`secpolicy_zinject`,
    /// `module/os/linux/zfs/policy.c`), and with `ENOENT` when no pool has the name.
    pub fn error_log(&self, pool: &str) -> Result<Vec<ErrorBookmark>, Error> {
        let ioc = Ioc::ErrorLog;
        let input = ZfsCmd::named(pool)?;
        let mut count = FIRST_COUNT;
        loop {
            let size = count
                .checked_mul(BOOKMARK_SIZE)
                .ok_or(Error::from_errno(ioc, Errno::ENOMEM))?;
            let mut dst = zeroed(size).ok_or_else(|| Error::from_errno(ioc, Errno::ENOMEM))?;
            match self.kernel.call_once(ioc, &input, &[], &mut dst) {
                (out, Ok(())) => {
                    let skipped = usize::try_from(out.zc_nvlist_dst_size)
                        .ok()
                        .filter(|&n| n <= count)
                        .ok_or(Error::BadReply {
                            ioc,
                            what: "more bookmarks than its buffer holds",
                        })?;
                    return Ok(bookmarks(&dst[skipped * BOOKMARK_SIZE..]));
                }
                (_, Err(Errno::ENOMEM)) => count = count.checked_mul(2).ok_or(Error::from_errno(ioc, Errno::ENOMEM))?,
                (_, Err(errno)) => return Err(Error::from_errno(ioc, errno)),
            }
        }
    }

    /// The name of a pool's dataset from its object number (`ZFS_IOC_DSOBJ_TO_DSNAME`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EPERM` unless the caller has `CAP_SYS_ADMIN` or was allowed `diff` on the dataset
    /// (`zfs_secpolicy_diff`, `module/zfs/zfs_ioctl.c`), and with `ENOENT` when the pool has no such dataset.
    pub fn dataset_name_by_id(&self, pool: &str, dataset: u64) -> Result<String, Error> {
        let ioc = Ioc::DsobjToDsname;
        let mut input = ZfsCmd::named(pool)?;
        input.zc_obj = dataset;
        let out = self.legacy(ioc, &input, &[])?;
        string(ioc, &out.zc_value)
    }

    /// The path of a file from the root of its filesystem, from the file's object number (`ZFS_IOC_OBJ_TO_PATH`).
    ///
    /// # Errors
    ///
    /// As for [`ZfsDevice::dataset_name_by_id`], and [`Error::Failed`] with `EINVAL` when the dataset is not a
    /// filesystem or a snapshot of one.
    pub fn object_path(&self, dataset: &str, object: u64) -> Result<PathBuf, Error> {
        let ioc = Ioc::ObjToPath;
        let mut input = ZfsCmd::named(dataset)?;
        input.zc_obj = object;
        let out = self.legacy(ioc, &input, &[])?;
        let len = out.zc_value.iter().position(|&b| b == 0).ok_or(Error::BadReply {
            ioc,
            what: "a path without its NUL",
        })?;
        Ok(PathBuf::from(OsStr::from_bytes(&out.zc_value[..len])))
    }
}

fn bookmarks(buffer: &[u8]) -> Vec<ErrorBookmark> {
    let word = |bytes: &[u8]| u64::from_ne_bytes(bytes.try_into().expect("eight bytes"));
    buffer
        .as_chunks::<BOOKMARK_SIZE>()
        .0
        .iter()
        .map(|b| ErrorBookmark {
            objset: word(&b[..8]),
            object: word(&b[8..16]),
            level: word(&b[16..24]) as i64,
            blkid: word(&b[24..]),
        })
        .collect()
}

#[cfg(test)]
mod tests;
