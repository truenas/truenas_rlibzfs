// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;

use crate::dataset::key::{WrappingKey, secret_payload};
use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::pack;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

/// The name in [`PoolCreateArgs::props`] of the list of the root dataset's properties (`ZPOOL_ROOTFS_PROPS`,
/// `include/sys/fs/zfs.h`).
pub const ROOT_DATASET_PROPS: &str = "root-props-nvl";

/// What [`ZfsDevice::pool_create`] creates.
#[derive(Clone, Copy, Debug)]
pub struct PoolCreateArgs<'a> {
    /// The pool's name.
    pub name: &'a str,
    /// The vdev tree: a vdev of type `root` whose `children` are the top-level vdevs, with the spares under `spares`
    /// and the cache devices under `l2cache`, as `make_root_vdev` builds it (`cmd/zpool/zpool_vdev.c`).
    pub config: &'a NvList,
    /// The pool's properties, with each feature to enable as `feature@<name>` holding a `u64` 0, and the root
    /// dataset's properties as a list under [`ROOT_DATASET_PROPS`].
    pub props: Option<&'a NvList>,
    /// The wrapping key of an encrypted root dataset, whose `encryption`, `keyformat` and `keylocation` go under
    /// [`ROOT_DATASET_PROPS`]. The configuration and the properties are then packed straight into `memfd_secret`
    /// memory, with the key, and reach the kernel only from there.
    pub key: Option<&'a WrappingKey>,
}

/// What [`ZfsDevice::pool_destroy`] sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolDestroyArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The line logged to the pool's history before it goes.
    pub history: Option<&'a str>,
}

impl ZfsDevice {
    /// Creates a pool on the vdevs of [`PoolCreateArgs::config`] and its root dataset (`ZFS_IOC_POOL_CREATE`;
    /// `spa_create`, `module/zfs/spa.c`). The kernel sets the root dataset's properties after it creates the pool,
    /// and destroys the pool again when it cannot set them (`zfs_ioc_pool_create`, `module/zfs/zfs_ioctl.c`). It
    /// writes the vdev labels and mounts nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EEXIST` when a pool has the name, `EBUSY` for a vdev that is in use, `EOVERFLOW` for
    /// one that is too small, `EINVAL` for a configuration or property the kernel refuses, and `EPERM` without the
    /// privilege. [`Error::SecretMemory`] when a key is given and no `memfd_secret` memory can be had.
    pub fn pool_create(&self, args: &PoolCreateArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::PoolCreate;
        let mut input = ZfsCmd::named(args.name)?;
        let created = match (args.props, args.key) {
            (props, Some(key)) => {
                let props = props.cloned().unwrap_or_default();
                let payload = secret_payload(ioc, Some(args.config), props, key)?;
                input.zc_nvlist_conf_size =
                    args.config
                        .packed_size()
                        .map_err(|source| Error::Encode { ioc, source })? as u64;
                self.legacy(ioc, &input, payload.as_slice())
            }
            (props, None) => {
                let mut src = pack(ioc, args.config)?;
                input.zc_nvlist_conf_size = src.len() as u64;
                if let Some(props) = props {
                    src.extend_from_slice(&pack(ioc, props)?);
                }
                self.legacy(ioc, &input, &src)
            }
        };
        created.map(drop)
    }

    /// Destroys a pool (`ZFS_IOC_POOL_DESTROY`; `spa_destroy`, `module/zfs/spa.c`), first logging
    /// [`PoolDestroyArgs::history`] to it, as `zpool destroy` logs its command line (`zfs_log_history`,
    /// `module/zfs/zfs_ioctl.c`). The kernel unmounts nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no pool has the name, which the kernel checks before the privilege,
    /// `EAGAIN` while the pool is suspended, `EBUSY` while one of its datasets is mounted or open, and `EPERM` without
    /// the privilege. [`Error::BadName`] for a message with a NUL.
    pub fn pool_destroy(&self, args: &PoolDestroyArgs<'_>) -> Result<(), Error> {
        let message = history_message(args.history)?;
        let input = ZfsCmd::named(args.pool)?;
        self.legacy(Ioc::PoolDestroy, &input, &message).map(drop)
    }
}

pub(crate) fn history_message(text: Option<&str>) -> Result<Vec<u8>, Error> {
    let Some(text) = text else {
        return Ok(Vec::new());
    };
    if text.contains('\0') {
        return Err(Error::BadName(text.to_owned()));
    }
    Ok([text.as_bytes(), b"\0"].concat())
}

#[cfg(test)]
mod tests;
