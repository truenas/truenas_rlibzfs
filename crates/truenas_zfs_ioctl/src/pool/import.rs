// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use bitflags::bitflags;
use truenas_nvpair::NvList;

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::{LEGACY_DST_SIZE, output, pack, returned_list};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;
use crate::pool::create::history_message;

/// The buffer of an import, which is sent once. It is fresh zeroed memory, of which only the pages that the kernel
/// writes are committed.
const IMPORT_DST_SIZE: usize = 16 << 20;

bitflags! {
    /// How the kernel imports a pool (`include/sys/fs/zfs.h`). These are the flags that the kernel reads. The header
    /// has others, such as `ZFS_IMPORT_ANY_HOST`, that only `zpool` reads.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ImportFlags: u64 {
        /// `ZFS_IMPORT_VERBATIM`: the configuration joins the pool namespace and the cache file as it is, and the pool
        /// is not loaded until something opens it.
        const VERBATIM = 0x1;
        /// `ZFS_IMPORT_MISSING_LOG`: a pool whose log devices are missing is imported, and what they held is lost.
        const MISSING_LOG = 0x4;
        /// `ZFS_IMPORT_TEMP_NAME`: the pool keeps the name of the configuration on disk, and has the new one only until
        /// it is exported.
        const TEMP_NAME = 0x10;
        /// `ZFS_IMPORT_SKIP_MMP`: the kernel does not look for another host that has a multihost pool imported.
        const SKIP_MMP = 0x20;
        /// `ZFS_IMPORT_CHECKPOINT`: the pool goes back to its checkpoint.
        const CHECKPOINT = 0x80;
    }
}

/// What [`ZfsDevice::pool_import`] imports.
#[derive(Clone, Copy, Debug)]
pub struct PoolImportArgs<'a> {
    /// The name to import the pool under, which the kernel also writes to the pool unless [`ImportFlags::TEMP_NAME`]
    /// is set.
    pub name: &'a str,
    /// The GUID of the pool, which the kernel compares with the `pool_guid` of the configuration.
    pub guid: u64,
    /// The configuration, as [`ZfsDevice::pool_tryimport`] returned it. A `load-policy` list in it asks the kernel to
    /// rewind a damaged pool (`zpool_get_load_policy`, `module/zcommon/zfs_comutil.c`).
    pub config: &'a NvList,
    /// The pool's properties. The kernel sets no more of them than `altroot`, `cachefile` and `readonly` when
    /// `readonly` is 1, and does not say so.
    pub props: Option<&'a NvList>,
    /// How to import the pool.
    pub flags: ImportFlags,
}

/// What [`ZfsDevice::pool_export`] exports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolExportArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// Exports a pool that uses a spare it shares with another pool.
    pub force: bool,
    /// Writes nothing to say that the pool was exported, neither to its labels nor to the cache file, so that both
    /// still show it as imported by this host.
    pub hardforce: bool,
    /// The line logged to the pool's history before it goes.
    pub history: Option<&'a str>,
}

impl ZfsDevice {
    /// Loads a pool that is not imported far enough to describe it, and returns the configuration it found, with the
    /// statistics of its vdevs and, under `load_info`, what it learned of the pool (`ZFS_IOC_POOL_TRYIMPORT`;
    /// `spa_tryimport`, `module/zfs/spa.c`). `config` needs at least `name`, `state`, `pool_guid` and `vdev_tree`. The
    /// kernel writes nothing to the pool. A pool that it cannot load still has a configuration, whose root vdev says
    /// why. For a multihost pool that another host may have imported, it waits some seconds for that host to write.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EINVAL` for a configuration that the kernel cannot read, and `EPERM` without the
    /// privilege.
    pub fn pool_tryimport(&self, config: &NvList) -> Result<NvList, Error> {
        let ioc = Ioc::PoolTryimport;
        let src = pack(ioc, config)?;
        let mut input = ZfsCmd::new();
        input.zc_nvlist_conf_size = src.len() as u64;
        let mut dst = vec![0; LEGACY_DST_SIZE.max(src.len().saturating_mul(32))];
        let out = self.kernel.legacy(ioc, &input, &src, &mut dst)?;
        output(ioc, &out, &dst)
    }

    /// Imports a pool, and returns the configuration it was given with what the load of the pool found under
    /// `load_info` (`ZFS_IOC_POOL_IMPORT`; `spa_import`, `module/zfs/spa.c`). The kernel mounts nothing and does not
    /// compare the pool's host with its own. It logs the import to the pool's internal history.
    ///
    /// The kernel stops the system for a configuration that has no `vdev_tree`.
    ///
    /// # Errors
    ///
    /// [`Error::ImportFailed`] with the configuration and `EEXIST` when a pool has the name or the pool is imported
    /// under another, `ENXIO` when devices the pool cannot do without are missing, `EREMOTEIO` for a multihost pool
    /// that another host has imported, `ENOTSUP` for one with features the module lacks, `EROFS` for a device that
    /// cannot be written, `EBUSY` for one in use, `EINVAL` for a GUID that is not the configuration's and for a
    /// property the kernel refuses, or `EIO` and `ECKSUM` (`EBADE`, `52`) for a damaged pool. [`Error::Failed`] with
    /// `EPERM` without the privilege, and `EINVAL` for a name that no pool can have. [`Error::BadReply`] when the
    /// configuration outgrows its buffer, since the kernel then does not say whether it imported the pool
    /// (`zfs_ioc_pool_import`, `module/zfs/zfs_ioctl.c`).
    pub fn pool_import(&self, args: &PoolImportArgs<'_>) -> Result<NvList, Error> {
        let ioc = Ioc::PoolImport;
        let mut input = ZfsCmd::named(args.name)?;
        input.zc_guid = args.guid;
        input.zc_cookie = args.flags.bits();
        let mut src = pack(ioc, args.config)?;
        input.zc_nvlist_conf_size = src.len() as u64;
        if let Some(props) = args.props {
            src.extend_from_slice(&pack(ioc, props)?);
        }
        let mut dst = vec![0; IMPORT_DST_SIZE.max(src.len().saturating_mul(4))];
        let (out, result) = self.kernel.call_once(ioc, &input, &src, &mut dst);
        if out.zc_nvlist_dst_filled != 0 && out.zc_nvlist_dst_size > dst.len() as u64 {
            return Err(Error::BadReply {
                ioc,
                what: "a configuration larger than its buffer, and not whether it imported the pool",
            });
        }
        match (result, returned_list(ioc, &out, &dst)?) {
            (Ok(()), Some(config)) => Ok(config),
            (Ok(()), None) => Err(Error::BadReply {
                ioc,
                what: "no output list",
            }),
            (Err(errno), Some(config)) => Err(Error::ImportFailed { errno, config }),
            (Err(errno), None) => Err(Error::from_errno(ioc, errno)),
        }
    }

    /// Exports a pool (`ZFS_IOC_POOL_EXPORT`; `spa_export`, `module/zfs/spa.c`), first logging
    /// [`PoolExportArgs::history`] to it, as `zpool export` logs its command line (`zfs_log_history`,
    /// `module/zfs/zfs_ioctl.c`). The kernel unmounts nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no pool has the name, which the kernel checks before the privilege, `EBUSY`
    /// while one of its datasets is mounted or open, `EXDEV` while it uses a spare that it shares with another pool,
    /// unless [`PoolExportArgs::force`] is set, `ZFS_ERR_EXPORT_IN_PROGRESS` while another thread exports it, `EAGAIN`
    /// while it is suspended, and `EPERM` without the privilege. [`Error::BadName`] for a message with a NUL.
    pub fn pool_export(&self, args: &PoolExportArgs<'_>) -> Result<(), Error> {
        let message = history_message(args.history)?;
        let mut input = ZfsCmd::named(args.pool)?;
        input.zc_cookie = u64::from(args.force);
        input.zc_guid = u64::from(args.hardforce);
        self.legacy(Ioc::PoolExport, &input, &message).map(drop)
    }
}

#[cfg(test)]
mod tests;
