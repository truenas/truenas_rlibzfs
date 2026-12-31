// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod altroot;
pub(crate) mod config;
pub(crate) mod create;
pub(crate) mod errlog;
pub(crate) mod explain;
pub(crate) mod find;
pub(crate) mod history;
pub(crate) mod import;
pub(crate) mod iostat;
pub(crate) mod label;
pub(crate) mod maintenance;
pub(crate) mod naming;
pub(crate) mod search;
pub(crate) mod set;
pub(crate) mod status;
pub(crate) mod topology;
pub(crate) mod vdev_props;
pub(crate) mod vdevs;

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{Errno, Ioc, ObjsetMask, ObjsetStatsArgs, PoolGetPropsArgs};

use crate::error::Error;
use crate::props::{PoolProp, PoolPropSet, PoolProps, kernel_props, prop_number};
use crate::zfs::Zfs;
pub use config::{
    ActionState, CheckpointState, CheckpointStats, PoolConfig, PoolState, RaidzExpandStats, RebuildState, RebuildStats,
    RemovalStats, ScanFunc, ScanState, ScanStats, Vdev, VdevAux, VdevState, VdevStats,
};
use status::{
    DATA_COMPAT_D, PoolStatus, SYSCONF_COMPAT_D, StatusInput, check_status, early_status, load_compat, system_hostid,
};

pub(crate) const SPA_VERSION_INITIAL: u64 = 1;
pub(crate) const SPA_VERSION_REFRESERVATION: u64 = 9;
pub(crate) const SPA_VERSION_USERREFS: u64 = 18;
pub(crate) const SPA_VERSION_HOLES: u64 = 19;
pub(crate) const SPA_VERSION_BEFORE_FEATURES: u64 = 28;
pub(crate) const SPA_VERSION_FEATURES: u64 = 5000;

/// The state of a pool feature, as `zpool get feature@...` shows it (`zpool_prop_get_feature`,
/// `lib/libzfs/libzfs_pool.c`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FeatureState {
    /// The pool has not enabled it.
    Disabled,
    /// The pool enabled it, and nothing uses it yet.
    Enabled,
    /// Something uses it, so the pool needs it.
    Active,
}

/// A pool's health, as `zpool list` and the `health` property show it (`zpool_get_state_str`,
/// `lib/libzfs/libzfs_pool.c`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Health {
    /// Every vdev works.
    Online,
    /// The pool works with reduced redundancy.
    Degraded,
    /// The pool cannot be used.
    Faulted,
    /// The pool is offline.
    Offline,
    /// The pool cannot be opened.
    Unavail,
    /// A device was removed.
    Removed,
    /// The pool's vdevs were split off.
    Split,
    /// I/O to the pool is suspended.
    Suspended,
    /// The root vdev is in a state with no name.
    Unknown,
}

impl Health {
    fn of(state: VdevState, aux: VdevAux) -> Self {
        match state {
            VdevState::Closed | VdevState::Offline => Self::Offline,
            VdevState::Removed => Self::Removed,
            VdevState::CantOpen => match aux {
                VdevAux::CorruptData | VdevAux::BadLog => Self::Faulted,
                VdevAux::SplitPool => Self::Split,
                _ => Self::Unavail,
            },
            VdevState::Faulted => Self::Faulted,
            VdevState::Degraded => Self::Degraded,
            VdevState::Healthy => Self::Online,
            _ => Self::Unknown,
        }
    }
}

impl fmt::Display for Health {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Online => "ONLINE",
            Self::Degraded => "DEGRADED",
            Self::Faulted => "FAULTED",
            Self::Offline => "OFFLINE",
            Self::Unavail => "UNAVAIL",
            Self::Removed => "REMOVED",
            Self::Split => "SPLIT",
            Self::Suspended => "SUSPENDED",
            Self::Unknown => "UNKNOWN",
        })
    }
}

bitflags::bitflags! {
    /// The parts of a pool beyond the properties in its [`PoolPropSet`] that a typed call asks for and that it got,
    /// as `statx` takes and returns a mask.
    #[derive(Copy, Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
    pub struct PoolMask: u32 {
        /// Want/got the configuration with the statistics of each vdev, in [`Pool::config`], and with it the
        /// feature states and the health (`ZFS_IOC_POOL_STATS`).
        const CONFIG = 1 << 0;
        /// Want/got the user properties, whose names hold a colon, in [`Pool::props`]. They come in the same ioctl
        /// as the other properties.
        const USER_PROPS = 1 << 1;
        /// Want/got the status that `zpool status` explains, in [`Pool::status`]. It implies
        /// [`PoolMask::CONFIG`], and reads the pool's properties, the host id and the compatibility files the
        /// `compatibility` property names.
        const STATUS = 1 << 2;
        /// Want/got the queues and histograms of each vdev's I/O that `zpool iostat` shows with `-q`, `-l`, `-w` and
        /// `-r`, in [`Vdev::io_stats`]. It implies [`PoolMask::CONFIG`], whose ioctl returns them.
        const IO_STATS = 1 << 3;
    }
}

/// An imported pool with the parts of it that were asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Pool {
    name: String,
    config: Option<PoolConfig>,
    error: Option<Errno>,
    health: Option<Health>,
    props: Option<PoolProps>,
    status: Option<PoolStatus>,
    mask: PoolMask,
}

impl Pool {
    /// The pool's name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The parts the answer holds.
    pub fn mask(&self) -> PoolMask {
        self.mask
    }

    /// The configuration, with the statistics of each vdev.
    pub fn config(&self) -> Option<&PoolConfig> {
        self.config.as_ref()
    }

    /// Why the kernel could not open the pool, such as `EIO` for a faulted pool, when it still had the
    /// configuration to return.
    pub fn error(&self) -> Option<Errno> {
        self.error
    }

    /// The properties that were asked for, as `zpool get` shows them, with the user properties when
    /// [`PoolMask::USER_PROPS`] was asked for. `None` when neither was asked for, or when the kernel could not open
    /// the pool to read them. `health` holds the root vdev's state as the kernel reports it, and [`Pool::health`]
    /// names it as the tools do.
    pub fn props(&self) -> Option<&PoolProps> {
        self.props.as_ref()
    }

    /// The status `zpool status` explains.
    pub fn status(&self) -> Option<&PoolStatus> {
        self.status.as_ref()
    }

    /// The health, as `zpool list` shows it, which comes with the configuration.
    pub fn health(&self) -> Option<Health> {
        self.health
    }

    /// The state of each feature of [`features`](fn@crate::features), whether the loaded module supports it or not, by
    /// name, and of each feature the pool enabled that the crate does not know, by GUID. Whether the pool lacks a
    /// feature that `zpool upgrade` would enable is what a dry run of [`Zfs::upgrade_pool`](crate::Zfs::upgrade_pool)
    /// tells.
    pub fn features(&self) -> Option<BTreeMap<String, FeatureState>> {
        let config = self.config.as_ref()?;
        let state = |count: Option<&u64>| match count {
            None => FeatureState::Disabled,
            Some(0) => FeatureState::Enabled,
            Some(_) => FeatureState::Active,
        };
        let known = crate::features::features();
        let mut states: BTreeMap<String, FeatureState> = known
            .iter()
            .map(|feature| (feature.name.to_owned(), state(config.feature_stats.get(feature.guid))))
            .collect();
        for (guid, count) in &config.feature_stats {
            if !known.iter().any(|feature| feature.guid == guid) {
                states.insert(guid.clone(), state(Some(count)));
            }
        }
        Some(states)
    }
}

/// The `load_info` list of a pool's configuration.
#[derive(Clone, Copy)]
pub(crate) struct LoadInfo<'a>(Option<&'a NvList>);

impl<'a> LoadInfo<'a> {
    pub(crate) fn of(config: &'a PoolConfig) -> Self {
        Self(config.load_info.as_ref())
    }

    pub(crate) fn number(self, name: &str) -> Option<u64> {
        self.0?.lookup(name).ok()
    }

    pub(crate) fn text(self, name: &str) -> Option<String> {
        match self.0?.get(name) {
            Some(NvValue::String(text)) => Some(text.to_string_lossy().into_owned()),
            _ => None,
        }
    }
}

/// Fills a pool's properties, and adds the default of each one it left out, as `zpool_get_prop_int` and
/// `zpool_get_prop_string` do (`lib/libzfs/libzfs_pool.c`).
pub(crate) fn pool_props(ioc: Ioc, list: &NvList) -> Result<PoolProps, Error> {
    kernel_props(ioc, std::slice::from_ref(list), &[])
}

/// What [`Zfs::pools`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolsArgs {
    /// The properties wanted of each pool, as for [`PoolArgs::props`].
    pub props: PoolPropSet,
    /// The other parts wanted of each pool.
    pub want: PoolMask,
}

/// What [`Zfs::pool`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolArgs<'a> {
    /// The pool's name.
    pub name: &'a str,
    /// The properties wanted. Any of them costs the one ioctl that reads every pool property, so the set chooses what
    /// the answer holds, and the default is none.
    pub props: PoolPropSet,
    /// The other parts wanted.
    pub want: PoolMask,
}

/// The imported pools with the parts asked for, from [`Zfs::pools`].
#[derive(Debug)]
pub struct Pools<'a> {
    zfs: &'a Zfs,
    names: std::vec::IntoIter<String>,
    props: PoolPropSet,
    want: PoolMask,
    host: Host,
}

#[derive(Debug, Default)]
struct Host {
    hostid: Option<u64>,
    supported: Option<Option<Vec<String>>>,
}

impl Host {
    fn hostid(&mut self) -> u64 {
        *self.hostid.get_or_insert_with(system_hostid)
    }

    fn supported(&mut self, zfs: &Zfs) -> Option<&[String]> {
        self.supported
            .get_or_insert_with(|| zfs.device().supported_pool_feature_guids().ok())
            .as_deref()
    }
}

impl Iterator for Pools<'_> {
    type Item = Result<Pool, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        for name in self.names.by_ref() {
            let args = PoolArgs {
                name: &name,
                props: self.props,
                want: self.want,
            };
            match self.zfs.pool_with(&args, &mut self.host) {
                Err(e) if e.errno() == Some(Errno::ENOENT) => {}
                other => return Some(other),
            }
        }
        None
    }
}

impl Zfs {
    /// Each imported pool with the parts in `want`, as [`Zfs::pool`] reads it, in the order of [`Zfs::pool_names`].
    /// The names are listed first, so a pool exported or destroyed before its turn is left out.
    ///
    /// # Errors
    ///
    /// Those of [`Zfs::pool_names`] here, and those of [`Zfs::pool`] from the iterator, which goes on with the next
    /// pool after one that fails, as `zpool list` does.
    pub fn pools(&self, args: &PoolsArgs) -> Result<Pools<'_>, Error> {
        Ok(Pools {
            zfs: self,
            names: self.pool_names()?.into_iter(),
            props: args.props,
            want: args.want,
            host: Host::default(),
        })
    }

    /// The names of the imported pools (`ZFS_IOC_POOL_CONFIGS`).
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::pool_configs`](truenas_zfs_ioctl::ZfsDevice::pool_configs).
    pub fn pool_names(&self) -> Result<Vec<String>, Error> {
        self.imported_pools()?
            .iter()
            .map(|pair| {
                pair.name_str().map(str::to_owned).ok_or(Error::BadReply {
                    ioc: Ioc::PoolConfigs,
                    what: "a pool name that is not UTF-8",
                })
            })
            .collect()
    }

    /// Whether an imported pool has the name, a faulted or suspended pool included. It asks for the fixed statistics of
    /// the pool's root dataset, as [`Zfs::resource_exists`] does. When the kernel fails that with anything but
    /// `ENOENT`, as it does for a pool it cannot open, it reads the list of imported pools (`ZFS_IOC_POOL_CONFIGS`),
    /// which holds the configuration of every pool and so costs more. The name of a filesystem, volume, snapshot or
    /// bookmark is no pool's.
    ///
    /// The kernel tries to load a faulted pool again whenever a call opens it (`spa_open_common`,
    /// `module/zfs/spa.c`), so this call tries to load one, as reading any part of it does.
    ///
    /// # Errors
    ///
    /// [`Error::Ioctl`] when the name does not fit the kernel's name buffer, and those of
    /// [`ZfsDevice::pool_configs`](truenas_zfs_ioctl::ZfsDevice::pool_configs).
    pub fn pool_exists(&self, name: &str) -> Result<bool, Error> {
        if name.contains(['/', '@', '#']) {
            return Ok(false);
        }
        match self.device().objset_stats(&ObjsetStatsArgs {
            name,
            want: ObjsetMask::empty(),
        }) {
            Ok(_) => Ok(true),
            Err(e) if e.errno() == Some(Errno::ENOENT) => Ok(false),
            Err(truenas_zfs_ioctl::Error::Failed { .. }) => Ok(self.imported_pools()?.contains(name)),
            Err(e) => Err(e.into()),
        }
    }

    /// The largest block a filesystem or volume of the pool takes, which the kernel reports as the hidden
    /// `maxblocksize` (`spa_prop_get_config`, `module/zfs/spa.c`).
    pub(crate) fn largest_block(&self, pool: &str) -> Result<u64, Error> {
        let ioc = Ioc::PoolGetProps;
        let props = match self.device().pool_get_props(&PoolGetPropsArgs { pool, opt_in: &[] }) {
            Err(e) if e.errno() == Some(Errno::ENOENT) => return Err(Error::NoSuchPool(pool.to_owned())),
            props => props?,
        };
        prop_number(&props, "maxblocksize").ok_or(Error::BadReply {
            ioc,
            what: "no maxblocksize that is a number",
        })
    }

    /// The configurations of the imported pools by name. The kernel also lists the pool that it makes for a moment to
    /// try an import, which has the GUID of the pool tried and a name that no pool can have (`spa_tryimport`,
    /// `module/zfs/spa.c`).
    fn imported_pools(&self) -> Result<NvList, Error> {
        let configs = self.device().pool_configs(0)?.ok_or(Error::BadReply {
            ioc: Ioc::PoolConfigs,
            what: "no configurations for generation 0",
        })?;
        let mut pools = NvList::new();
        pools.extend(
            configs
                .configs
                .into_iter()
                .filter(|pool| !pool.name().to_bytes().starts_with(b"$import")),
        );
        Ok(pools)
    }

    /// Returns an imported pool with the properties and parts that `args` asks for. With nothing asked for it only
    /// checks the name, as [`Zfs::pool_exists`] does. The configuration's call can block while the pool is
    /// suspended.
    ///
    /// # Errors
    ///
    /// [`Error::Ioctl`] with `ENOENT` when no pool has the name, or [`Error::NoSuchPool`] when nothing was asked
    /// for, and the errors of reading the host id and the compatibility files for [`PoolMask::STATUS`].
    pub fn pool(&self, args: &PoolArgs<'_>) -> Result<Pool, Error> {
        self.pool_with(args, &mut Host::default())
    }

    fn pool_with(&self, args: &PoolArgs<'_>, host: &mut Host) -> Result<Pool, Error> {
        let name = args.name;
        let mut want = args.want;
        if want.intersects(PoolMask::STATUS | PoolMask::IO_STATS) {
            want |= PoolMask::CONFIG;
        }
        let user = want.contains(PoolMask::USER_PROPS);
        let answer_props = !args.props.is_empty() || user;
        let read_props = answer_props || want.contains(PoolMask::STATUS);
        if !want.contains(PoolMask::CONFIG) && !read_props && !self.pool_exists(name)? {
            return Err(Error::NoSuchPool(name.to_owned()));
        }
        let mut mask = PoolMask::empty();
        let (config, error) = if want.contains(PoolMask::CONFIG) {
            let stats = self.device().pool_stats(name)?;
            mask |= want & (PoolMask::CONFIG | PoolMask::IO_STATS);
            let config = PoolConfig::with(Ioc::PoolStats, &stats.config, want.contains(PoolMask::IO_STATS))?;
            (Some(config), stats.error)
        } else {
            (None, None)
        };
        let all = if read_props {
            match self.device().pool_get_props(&PoolGetPropsArgs {
                pool: name,
                opt_in: &[],
            }) {
                Ok(list) => Some(pool_props(Ioc::PoolGetProps, &list)?),
                Err(truenas_zfs_ioctl::Error::Failed { .. }) if error.is_some() => None,
                Err(e) => return Err(e.into()),
            }
        } else {
            None
        };
        let props = all.as_ref();
        let status = match &config {
            Some(config) if want.contains(PoolMask::STATUS) => {
                let compatibility = props.and_then(|p| p.string(PoolProp::Compatibility)).unwrap_or("");
                let input = StatusInput {
                    importable: false,
                    hostid: host.hostid(),
                    compatibility,
                    compat: load_compat(compatibility, Path::new(SYSCONF_COMPAT_D), Path::new(DATA_COMPAT_D)),
                    ashift: props.and_then(|p| p.number(PoolProp::Ashift)).unwrap_or(0),
                    supported: host.supported(self),
                    ignore_non_native_ashift: std::env::var_os("ZPOOL_STATUS_NON_NATIVE_ASHIFT_IGNORE").is_some(),
                };
                mask |= PoolMask::STATUS;
                Some(check_status(config, &input)?)
            }
            _ => None,
        };
        let health = match &config {
            Some(config) => Some(health(config, error, status, || host.hostid())?),
            None => None,
        };
        let props = all.filter(|_| answer_props).map(|mut props| {
            props.keep(|prop| args.props.contains(prop), user);
            props
        });
        if props.is_some() && user {
            mask |= PoolMask::USER_PROPS;
        }
        Ok(Pool {
            name: name.to_owned(),
            config,
            error,
            health,
            props,
            status,
            mask,
        })
    }
}

/// A pool's health, as `zpool_get_state_str` decides it (`lib/libzfs/libzfs_pool.c`).
pub(crate) fn health(
    config: &PoolConfig,
    error: Option<Errno>,
    status: Option<PoolStatus>,
    hostid: impl FnOnce() -> u64,
) -> Result<Health, Error> {
    if error.is_some() {
        return Ok(Health::Faulted);
    }
    let suspended = match status {
        Some(status) => status.is_suspended(),
        None => config.suspended.is_some() && early_status(config, hostid())?.is_some_and(PoolStatus::is_suspended),
    };
    if suspended {
        return Ok(Health::Suspended);
    }
    let stats = config.root_stats()?;
    Ok(Health::of(stats.state, stats.aux))
}

#[cfg(test)]
mod tests;
