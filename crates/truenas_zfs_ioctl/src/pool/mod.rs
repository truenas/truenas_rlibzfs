// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod action;
pub(crate) mod create;
pub(crate) mod errlog;
pub(crate) mod history;
pub(crate) mod import;
pub(crate) mod vdev;

use truenas_nvpair::NvList;

use crate::device::ZfsDevice;
use crate::error::{Errno, Error};
use crate::kernel::call::{LEGACY_DST_SIZE, output, pack};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

const ZPOOL_GET_PROPS_NAMES: &str = "get_props_names";

/// The configuration of every imported pool, from [`ZfsDevice::pool_configs`].
#[derive(Clone, Debug, PartialEq)]
pub struct PoolConfigs {
    /// The generation of the pool namespace that the configurations belong to. The kernel moves it on each time it
    /// rewrites its configuration cache (`spa_write_cachefile`, `module/zfs/spa_config.c`).
    pub generation: u64,
    /// One nested list per pool, named after the pool.
    pub configs: NvList,
}

/// A pool's configuration, from [`ZfsDevice::pool_stats`].
#[derive(Clone, Debug, PartialEq)]
pub struct PoolStats {
    /// The configuration, with the statistics of each vdev.
    pub config: NvList,
    /// Why the kernel could not open the pool, such as `EIO` for a faulted pool, when it still had the configuration
    /// to return (`zfs_ioc_pool_stats`, `module/zfs/zfs_ioctl.c`).
    pub error: Option<Errno>,
}

/// What [`ZfsDevice::pool_get_props`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolGetPropsArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The properties that are hidden or slow to compute, such as `dedupcached`, which the kernel returns only when
    /// they are named here.
    pub opt_in: &'a [&'a str],
}

/// What [`ZfsDevice::pool_set_props`] sets.
#[derive(Clone, Copy, Debug)]
pub struct PoolSetPropsArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// Each property by name with its new value: a `u64` for a number property and for the number of an index
    /// property's value, a string for a string property and for a user property, and `0` under `feature@NAME` to
    /// enable a feature.
    pub props: &'a NvList,
}

impl ZfsDevice {
    /// Returns the configuration of every imported pool unless the pool namespace is still at `generation`, in which
    /// case it returns `None` (`ZFS_IOC_POOL_CONFIGS`). The kernel's generation starts at 1, so 0 always returns the
    /// configurations.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EINTR` when a signal arrives while the kernel waits for the pool namespace.
    pub fn pool_configs(&self, generation: u64) -> Result<Option<PoolConfigs>, Error> {
        let ioc = Ioc::PoolConfigs;
        let mut input = ZfsCmd::new();
        input.zc_cookie = generation;
        let mut dst = vec![0; LEGACY_DST_SIZE];
        match self.kernel.call(ioc, &input, &[], &mut dst) {
            Ok(out) => Ok(Some(PoolConfigs {
                generation: out.zc_cookie,
                configs: output(ioc, &out, &dst)?,
            })),
            Err(Errno::EEXIST) => Ok(None),
            Err(errno) => Err(Error::from_errno(ioc, errno)),
        }
    }

    /// Returns the generation of the pool namespace unless it is still `generation`, in which case it returns `None`,
    /// as [`ZfsDevice::pool_configs`] does but without the configurations. The ioctl goes with no output buffer, so
    /// the kernel fails it with `ENOMEM` once it has put its generation in `zc_cookie` (`spa_all_configs`,
    /// `module/zfs/spa_config.c`, and `put_nvlist`, `module/zfs/zfs_ioctl.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EINTR` when a signal arrives while the kernel waits for the pool namespace.
    pub fn pool_generation(&self, generation: u64) -> Result<Option<u64>, Error> {
        let ioc = Ioc::PoolConfigs;
        let mut input = ZfsCmd::new();
        input.zc_cookie = generation;
        match self.kernel.call_once(ioc, &input, &[], &mut []) {
            (_, Err(Errno::EEXIST)) => Ok(None),
            (out, Ok(())) => Ok(Some(out.zc_cookie)),
            (out, Err(Errno::ENOMEM)) if out.zc_nvlist_dst_filled != 0 => Ok(Some(out.zc_cookie)),
            (_, Err(errno)) => Err(Error::from_errno(ioc, errno)),
        }
    }

    /// Returns the configuration of an imported pool with the statistics of its vdevs (`ZFS_IOC_POOL_STATS`). The
    /// call can block while the pool is suspended.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no pool has the name.
    pub fn pool_stats(&self, pool: &str) -> Result<PoolStats, Error> {
        let ioc = Ioc::PoolStats;
        let input = ZfsCmd::named(pool)?;
        let mut dst = vec![0; LEGACY_DST_SIZE];
        let out = self.kernel.legacy(ioc, &input, &[], &mut dst)?;
        let error = i32::try_from(out.zc_cookie).map_err(|_| Error::BadReply {
            ioc,
            what: "an error number out of range",
        })?;
        Ok(PoolStats {
            config: output(ioc, &out, &dst)?,
            error: (error != 0).then_some(Errno(error)),
        })
    }

    /// Returns the properties of an imported pool, each as a nested list holding its `value` and `source`
    /// (`ZFS_IOC_POOL_GET_PROPS`). The kernel leaves out the properties nothing set and the few that are hidden or
    /// slow to compute unless they are named in [`PoolGetPropsArgs::opt_in`].
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no pool has the name, and [`Error::BadArgs`] from a module that does not
    /// take `opt_in`.
    pub fn pool_get_props(&self, args: &PoolGetPropsArgs<'_>) -> Result<NvList, Error> {
        let mut list = NvList::new();
        if !args.opt_in.is_empty() {
            list.push_string_array(ZPOOL_GET_PROPS_NAMES, args.opt_in)
                .map_err(|_| Error::BadName(args.opt_in.join(",")))?;
        }
        self.kernel.new_style(Ioc::PoolGetProps, args.pool, &list)
    }

    /// Sets properties of an imported pool, or enables features (`ZFS_IOC_POOL_SET_PROPS`). The kernel checks every
    /// property before it sets any, and then sets them all in one transaction (`spa_prop_set`, `module/zfs/spa.c`). Its
    /// checks cover the values of the properties it knows to check, such as `comment`, `cachefile`, `bootfs` and the
    /// on/off properties, but not that a property can be set: it stores a read-only property such as `size` as given.
    /// It applies `cachefile` only when it is the only property in the list, and then without checking it, and checks
    /// and drops it from a longer list (`zfs_ioc_pool_set_props`, `module/zfs/zfs_ioctl.c`). It trusts the type of some
    /// values, and stops the system on a user property or a `compatibility` whose value is not a string
    /// (`fnvpair_value_string` in `spa_prop_validate` and `spa_sync_props`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no pool has the name, `EINVAL` for a value the kernel refuses, `EPERM`
    /// without the privilege to configure pools, and `EROFS` for a pool imported read-only.
    pub fn pool_set_props(&self, args: &PoolSetPropsArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::PoolSetProps;
        let input = ZfsCmd::named(args.pool)?;
        self.legacy(ioc, &input, &pack(ioc, args.props)?).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use truenas_nvpair::CStrings;

    use super::*;
    use crate::testing::{fake, name, put_nvlist, recording, zfs_define};

    fn props(guid: u64) -> NvList {
        let mut value = NvList::new();
        value.push("value", guid).unwrap();
        let mut list = NvList::new();
        list.push("guid", value).unwrap();
        list
    }

    #[test]
    fn pool_stats_reports_the_error_the_kernel_leaves_in_the_cookie() {
        let dev = fake(|_, cmd, _, dst| {
            cmd.zc_cookie = Errno::EIO.0 as u64;
            put_nvlist(cmd, dst, &props(1))
        });
        let stats = dev.pool_stats("tank").unwrap();
        assert_eq!(stats.error, Some(Errno::EIO));
        assert_eq!(stats.config, props(1));
    }

    #[test]
    fn an_unchanged_pool_namespace_returns_no_configurations() {
        let dev = fake(|_, cmd, _, dst| {
            if cmd.zc_cookie == 7 {
                return Err(Errno::EEXIST);
            }
            cmd.zc_cookie = 7;
            put_nvlist(cmd, dst, &props(7))
        });
        let configs = dev.pool_configs(0).unwrap().unwrap();
        assert_eq!((configs.generation, configs.configs), (7, props(7)));
        assert_eq!(dev.pool_configs(7).unwrap(), None);
    }

    #[test]
    fn the_generation_check_sends_no_buffer_and_reads_the_cookie_the_kernel_moved() {
        let configs = Arc::new(Mutex::new(Vec::new()));
        let seen = configs.clone();
        let dev = fake(move |_, cmd, _, dst| {
            seen.lock().unwrap().push((cmd.zc_nvlist_dst, cmd.zc_nvlist_dst_size));
            if cmd.zc_cookie == 9 {
                return Err(Errno::EEXIST);
            }
            cmd.zc_cookie = 9;
            put_nvlist(cmd, dst, &props(9))
        });
        assert_eq!(dev.pool_generation(0).unwrap(), Some(9));
        assert_eq!(dev.pool_generation(9).unwrap(), None);
        assert_eq!(*configs.lock().unwrap(), [(0, 0), (0, 0)]);
        let oom = fake(|_, _, _, _| Err(Errno::ENOMEM));
        assert!(matches!(
            oom.pool_generation(0),
            Err(Error::Failed {
                errno: Errno::ENOMEM,
                ..
            })
        ));
    }

    #[test]
    fn opt_in_pool_properties_are_sent_as_a_string_array() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let seen = sent.clone();
        let dev = fake(move |ioc, cmd, src, dst| {
            assert_eq!((ioc, name(cmd).as_str()), (Ioc::PoolGetProps, "tank"));
            let args = NvList::unpack(src).unwrap();
            let names = args.lookup_opt::<&CStrings>(ZPOOL_GET_PROPS_NAMES).unwrap();
            seen.lock()
                .unwrap()
                .push(names.map(|n| n.iter().map(|s| s.to_str().unwrap().to_owned()).collect()));
            put_nvlist(cmd, dst, &props(1))
        });
        let get = |opt_in| dev.pool_get_props(&PoolGetPropsArgs { pool: "tank", opt_in });
        assert_eq!(get(&[]).unwrap(), props(1));
        get(&["dedupcached", "other"]).unwrap();
        assert_eq!(
            *sent.lock().unwrap(),
            [None, Some(vec!["dedupcached".to_owned(), "other".to_owned()])]
        );
    }

    #[test]
    fn pool_set_props_sends_the_list_under_the_pool_name() {
        let (dev, sent) = recording(|_, _, _| Ok(()));
        let mut props = NvList::new();
        props.push_string("comment", "spare shelf").unwrap();
        props.push("feature@zstd_compress", 0u64).unwrap();
        dev.pool_set_props(&PoolSetPropsArgs {
            pool: "tank",
            props: &props,
        })
        .unwrap();
        assert_eq!(*sent.lock().unwrap(), [(Ioc::PoolSetProps, "tank".to_owned(), props)]);
    }

    #[test]
    fn constants_match_the_zfs_tree() {
        if let Some(names) = zfs_define("ZPOOL_GET_PROPS_NAMES") {
            assert_eq!(names, ZPOOL_GET_PROPS_NAMES);
        }
    }
}
