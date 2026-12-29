// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::pack;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

const GET_VDEV: &str = "vdevprops_get_vdev";
const GET_PROPS: &str = "vdevprops_get_props";

const VDEV_STATE_OFFLINE: u64 = 2;
const VDEV_STATE_ONLINE: u64 = 7;
const ZFS_OFFLINE_TEMPORARY: u64 = 0x1;

/// What [`ZfsDevice::vdev_get_props`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VdevGetPropsArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The GUID of the vdev.
    pub guid: u64,
    /// The properties wanted, or none for the strings the vdev's ZAP holds.
    pub props: Option<&'a [&'a str]>,
}

/// What [`ZfsDevice::vdev_add`] sends.
#[derive(Clone, Copy, Debug)]
pub struct VdevAddArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// A root vdev that holds the new top-level vdevs as its children, and the new hot spares and cache devices
    /// under `spares` and `l2cache`, as a pool's configuration holds them.
    pub config: &'a NvList,
    /// Whether the kernel refuses a new top-level vdev whose ashift differs from the one that every top-level vdev
    /// of the pool shares, with `ZFS_ERR_ASHIFT_MISMATCH` (`spa_vdev_add`, `module/zfs/spa.c`).
    pub check_ashift: bool,
}

/// What [`ZfsDevice::vdev_attach`] sends.
#[derive(Clone, Copy, Debug)]
pub struct VdevAttachArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The GUID of the vdev attached to or replaced.
    pub guid: u64,
    /// A root vdev whose one child is the new leaf.
    pub config: &'a NvList,
    /// Whether the new leaf replaces the vdev, rather than mirroring a leaf or widening a raidz vdev.
    pub replacing: bool,
    /// Whether the new leaf is rebuilt sequentially rather than resilvered (`spa_vdev_attach`, `module/zfs/spa.c`).
    pub rebuild: bool,
}

/// What [`ZfsDevice::vdev_online`] sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VdevOnlineArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The GUID of the leaf.
    pub guid: u64,
    /// The `ZFS_ONLINE_*` flags (`include/sys/fs/zfs.h`), such as `ZFS_ONLINE_EXPAND` (`0x8`), which grows the
    /// leaf's top-level vdev to the size of its devices (`vdev_online`, `module/zfs/vdev.c`).
    pub flags: u64,
}

/// What [`ZfsDevice::vdev_offline`] sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VdevOfflineArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The GUID of the leaf.
    pub guid: u64,
    /// Whether the leaf comes back online when the pool is next imported.
    pub temporary: bool,
}

impl ZfsDevice {
    /// Adds the top-level vdevs, hot spares and cache devices of [`VdevAddArgs::config`] to a pool
    /// (`ZFS_IOC_VDEV_ADD`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with the kernel's error, such as `EBUSY` for a device that is in use or named twice,
    /// `EOVERFLOW` for one smaller than 64 MiB, `EINVAL` for a raidz or dRAID vdev in a pool that has removed a
    /// vdev, and `ZFS_ERR_ASHIFT_MISMATCH` as [`VdevAddArgs::check_ashift`] says.
    pub fn vdev_add(&self, args: &VdevAddArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::VdevAdd;
        let mut input = ZfsCmd::named(args.pool)?;
        let config = pack(ioc, args.config)?;
        input.zc_nvlist_conf_size = config.len() as u64;
        input.set_flags(u32::from(args.check_ashift));
        self.legacy(ioc, &input, &config).map(drop)
    }

    /// Attaches the leaf of [`VdevAttachArgs::config`] to a vdev, or replaces the vdev with it
    /// (`ZFS_IOC_VDEV_ATTACH`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with the kernel's error, such as `ENODEV` for no vdev with the GUID, `ENOTSUP` for a vdev
    /// that the leaf cannot be attached to, `EBUSY` for a device in use, `EOVERFLOW` for one too small and `EDOM`
    /// for one whose sector size the vdev cannot take.
    pub fn vdev_attach(&self, args: &VdevAttachArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::VdevAttach;
        let mut input = ZfsCmd::named(args.pool)?;
        let config = pack(ioc, args.config)?;
        input.zc_nvlist_conf_size = config.len() as u64;
        input.zc_guid = args.guid;
        input.zc_cookie = u64::from(args.replacing);
        input.zc_simple = u8::from(args.rebuild);
        self.legacy(ioc, &input, &config).map(drop)
    }

    /// Detaches a leaf from its mirror, or from the replacing or spare vdev it is in (`ZFS_IOC_VDEV_DETACH`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENODEV` for no vdev with the GUID, `ENOTSUP` for a leaf in no such vdev, and `EBUSY`
    /// for the last leaf with valid data.
    pub fn vdev_detach(&self, pool: &str, guid: u64) -> Result<(), Error> {
        self.vdev_command(Ioc::VdevDetach, pool, |cmd| cmd.zc_guid = guid)
    }

    /// Starts removing a top-level vdev, or removes a hot spare, cache or log device (`ZFS_IOC_VDEV_REMOVE`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with the kernel's error, such as `ENOENT` for no vdev with the GUID, `EALREADY` for a vdev
    /// already being removed, `EBUSY` while another removal is under way, and `EINVAL` for a pool with a raidz
    /// vdev or with top-level vdevs of mixed sector sizes.
    pub fn vdev_remove(&self, pool: &str, guid: u64) -> Result<(), Error> {
        self.vdev_command(Ioc::VdevRemove, pool, |cmd| cmd.zc_guid = guid)
    }

    /// Stops the removal under way in a pool (`ZFS_IOC_VDEV_REMOVE`, with `zc_cookie` set).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOTACTIVE` (`ENOANO`, 55) when no removal is under way.
    pub fn vdev_remove_cancel(&self, pool: &str) -> Result<(), Error> {
        self.vdev_command(Ioc::VdevRemove, pool, |cmd| cmd.zc_cookie = 1)
    }

    /// Brings a leaf online and returns the `vdev_state_t` it is left in, such as `7` for healthy
    /// (`ZFS_IOC_VDEV_SET_STATE` with `VDEV_STATE_ONLINE`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENODEV` for no vdev with the GUID, and `ENOTSUP` for an available hot spare or a
    /// cache device asked to expand, or in a pool with `autoexpand` on.
    pub fn vdev_online(&self, args: &VdevOnlineArgs<'_>) -> Result<u64, Error> {
        let ioc = Ioc::VdevSetState;
        let mut input = ZfsCmd::named(args.pool)?;
        input.zc_guid = args.guid;
        input.zc_cookie = VDEV_STATE_ONLINE;
        input.zc_obj = args.flags;
        Ok(self.legacy(ioc, &input, &[])?.zc_cookie)
    }

    /// Takes a leaf offline, until it is brought online again or, with [`VdevOfflineArgs::temporary`], until the pool
    /// is next imported (`ZFS_IOC_VDEV_SET_STATE` with `VDEV_STATE_OFFLINE`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENODEV` for no vdev with the GUID, `ENOTSUP` for a vdev that is not a leaf or is a
    /// dRAID spare, `EBUSY` when the pool would be left without a valid copy of its data, and `EEXIST` for a log
    /// device whose records have not been replayed.
    pub fn vdev_offline(&self, args: &VdevOfflineArgs<'_>) -> Result<(), Error> {
        self.vdev_command(Ioc::VdevSetState, args.pool, |cmd| {
            cmd.zc_guid = args.guid;
            cmd.zc_cookie = VDEV_STATE_OFFLINE;
            cmd.zc_obj = if args.temporary { ZFS_OFFLINE_TEMPORARY } else { 0 };
        })
    }

    fn vdev_command(&self, ioc: Ioc, pool: &str, set: impl FnOnce(&mut ZfsCmd)) -> Result<(), Error> {
        let mut input = ZfsCmd::named(pool)?;
        set(&mut input);
        self.legacy(ioc, &input, &[]).map(drop)
    }

    /// Properties of a vdev, each a nested list holding its `value` and `source` (`ZFS_IOC_VDEV_GET_PROPS`).
    ///
    /// The kernel stops at the first property of a request that it keeps in the vdev's ZAP and finds unset
    /// (`vdev_prop_get`, `module/zfs/vdev.c`). Asked for no property, it lists the strings the ZAP holds, and a
    /// spare or cache device, which has no ZAP, fails that with `EINVAL`.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no pool has the name or the pool has no vdev with the GUID.
    pub fn vdev_get_props(&self, args: &VdevGetPropsArgs<'_>) -> Result<NvList, Error> {
        let mut list = NvList::new();
        list.push(GET_VDEV, NvValue::Uint64(args.guid)).expect("a short name");
        if let Some(names) = args.props {
            let mut props = NvList::new();
            for name in names {
                props
                    .push(name, NvValue::Uint64(0))
                    .map_err(|_| Error::BadName((*name).to_owned()))?;
            }
            list.push(GET_PROPS, NvValue::Nvlist(props)).expect("a short name");
        }
        self.kernel.new_style(Ioc::VdevGetProps, args.pool, &list)
    }
}

#[cfg(test)]
mod tests;
