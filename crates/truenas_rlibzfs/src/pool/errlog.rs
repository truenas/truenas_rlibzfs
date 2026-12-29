// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::OsString;
use std::path::PathBuf;

use crate::error::Error;
use crate::resource::mounts::MountLookup;
use crate::zfs::Zfs;

/// An object of which the pool could not read a block, from the pool's error log.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ErrorEntry {
    /// The objset number of the resource, or 0 for the pool's own metadata.
    pub objset: u64,
    /// The object's number within the resource.
    pub object: u64,
}

impl ErrorEntry {
    /// An entry, for code that resolves entries it has kept.
    pub fn new(objset: u64, object: u64) -> Self {
        Self { objset, object }
    }
}

impl Zfs {
    /// The objects in a pool's error log, each once and in order of objset and then object
    /// (`ZFS_IOC_ERROR_LOG`). The log holds a bookmark for each block, and this keeps one entry for each object as
    /// `zpool_get_errlog` does (`lib/libzfs/libzfs_pool.c`), though libzfs orders them by their bytes in memory.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::error_log`](truenas_zfs_ioctl::ZfsDevice::error_log).
    pub fn error_log(&self, pool: &str) -> Result<Vec<ErrorEntry>, Error> {
        let mut out: Vec<ErrorEntry> = self
            .device()
            .error_log(pool)?
            .iter()
            .map(|b| ErrorEntry::new(b.objset, b.object))
            .collect();
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }

    /// The name of a pool's resource from its objset number, as
    /// [`ZfsDevice::dataset_name_by_id`](truenas_zfs_ioctl::ZfsDevice::dataset_name_by_id) reads it.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::dataset_name_by_id`](truenas_zfs_ioctl::ZfsDevice::dataset_name_by_id).
    pub fn resource_name_by_id(&self, pool: &str, objset: u64) -> Result<String, Error> {
        Ok(self.device().dataset_name_by_id(pool, objset)?)
    }

    /// The path of a file from the root of its filesystem, as
    /// [`ZfsDevice::object_path`](truenas_zfs_ioctl::ZfsDevice::object_path) reads it.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::object_path`](truenas_zfs_ioctl::ZfsDevice::object_path).
    pub fn object_path(&self, resource: &str, object: u64) -> Result<PathBuf, Error> {
        Ok(self.device().object_path(resource, object)?)
    }

    /// The name `zpool status -v` shows for an entry of a pool's error log (`zpool_obj_to_path`,
    /// `lib/libzfs/libzfs_pool.c`): the file's path under its mount point when its filesystem is mounted, and
    /// `NAME:PATH`, with the resource's name, when it is not. The pool's metadata shows as `<metadata>:<0xOBJECT>`, a
    /// resource with no name as `<0xOBJSET>:<0xOBJECT>`, and an object with no path as `NAME:<0xOBJECT>`.
    ///
    /// # Errors
    ///
    /// [`Error::Mounts`] when the mount table cannot be read. A failed name lookup shows as numbers, as in libzfs.
    pub fn error_entry_path(&self, pool: &str, entry: ErrorEntry) -> Result<OsString, Error> {
        if entry.objset == 0 {
            return Ok(format!("<metadata>:<{:#x}>", entry.object).into());
        }
        let Ok(resource) = self.device().dataset_name_by_id(pool, entry.objset) else {
            return Ok(format!("<{:#x}>:<{:#x}>", entry.objset, entry.object).into());
        };
        let Ok(path) = self.device().object_path(&resource, entry.object) else {
            return Ok(format!("{resource}:<{:#x}>", entry.object).into());
        };
        let mut out = match MountLookup::new(&self.mounts).point(&resource)? {
            Some(point) => point.into_os_string(),
            None => OsString::from(format!("{resource}:")),
        };
        out.push(path.as_os_str());
        Ok(out)
    }
}

/// Entry points for the targets in `fuzz/`.
#[cfg(feature = "__fuzz")]
pub mod fuzz {
    use truenas_zfs_ioctl::Errno;
    use truenas_zfs_ioctl::testing::BOOKMARK_SIZE;

    use super::ErrorEntry;
    use crate::error::Error;
    use crate::zfs::Zfs;

    /// Reads the error log of a kernel that holds `bookmarks`, each an objset and an object number, and copies them
    /// out last to first as `copyout_entry` does (`module/zfs/spa_errlog.c`).
    pub fn error_log(bookmarks: Vec<(u64, u64)>) -> Result<Vec<ErrorEntry>, Error> {
        let zfs = Zfs::fake(move |_, cmd, _, dst| {
            for (i, &(objset, object)) in bookmarks.iter().enumerate() {
                if cmd.zc_nvlist_dst_size == 0 {
                    return Err(Errno::ENOMEM);
                }
                cmd.zc_nvlist_dst_size -= 1;
                let at = cmd.zc_nvlist_dst_size as usize * BOOKMARK_SIZE;
                let slot = &mut dst[at..at + BOOKMARK_SIZE];
                slot[..8].copy_from_slice(&objset.to_ne_bytes());
                slot[8..16].copy_from_slice(&object.to_ne_bytes());
                slot[16..24].copy_from_slice(&(i as u64).to_ne_bytes());
                slot[24..].copy_from_slice(&u64::MAX.to_ne_bytes());
            }
            Ok(())
        });
        zfs.error_log("fuzz")
    }
}

#[cfg(test)]
mod tests;
