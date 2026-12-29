// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod log;

use std::sync::Mutex;

use truenas_zfs_ioctl::{ModuleVersion, PoolFeature, PropertyClass, PropertyInfo, ZfsDevice};

use crate::error::Error;
use crate::pool::altroot::Altroots;
use crate::resource::mounts::MountTable;

/// What [`OpenArgs::default`] puts in front of each line a call logs to a pool's history.
pub const DEFAULT_HISTORY_PREFIX: &str = "truenas-rlibzfs: ";

/// How [`Zfs::open_with`] and [`Zfs::from_device`] set up a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OpenArgs<'a> {
    /// What goes in front of the line that each call that changes a resource or pool logs to the pool's history, as
    /// `zfs` and `zpool` log their command lines and in the words truenas_pylibzfs logs them, or `None` for no line.
    /// [`OpenArgs::default`] gives [`DEFAULT_HISTORY_PREFIX`].
    pub history_prefix: Option<&'a str>,
}

impl Default for OpenArgs<'_> {
    fn default() -> Self {
        Self {
            history_prefix: Some(DEFAULT_HISTORY_PREFIX),
        }
    }
}

/// A handle on the ZFS kernel module, which reads and changes pools and resources in the form `zpool` and `zfs` show
/// them.
///
/// Beyond the open device it keeps the prefix of its history lines and two caches, which threads share with the
/// handle. One holds the pools' alternate roots, which [`Altroot`](crate::Altroot) describes. The other holds what
/// the handle has read of the caller's mount table, for `mounted`, the properties a mount overrides and the calls that
/// unmount a resource or change its mounts. It stays exact:
///
/// - A call that needs it first lists the mounts. Mount IDs are never reused, so the list shows exactly which mounts
///   came and went, and the handle keeps what it knew of the others.
/// - The `statmount` that reads a mount's options also checks the mount's name.
/// - Before a call takes a resource for not mounted, it asks the mounted filesystems of the resource's pool, or
///   for a snapshot its pool's mounted snapshots, for their names again, once for each call or walk. A rename changes
///   a mount's name and nothing else (`zpl_show_devname`, `module/os/linux/zfs/zpl_super.c`), and never moves a
///   dataset to another pool or turns a filesystem into a snapshot.
///
/// A mounted resource thus costs two system calls whatever the size of the mount table. A call or walk holds that
/// cache while it lasts, and a read made meanwhile reads the mount table itself.
#[derive(Debug)]
pub struct Zfs {
    device: ZfsDevice,
    history: Option<String>,
    pub(crate) altroots: Mutex<Altroots>,
    pub(crate) mounts: Mutex<MountTable>,
}

const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<Zfs>();
};

impl Zfs {
    /// Opens the module through [`ZfsDevice::open`], with the history prefix of [`OpenArgs::default`].
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::open`].
    pub fn open() -> Result<Self, Error> {
        Self::open_with(&OpenArgs::default())
    }

    /// Opens the module through [`ZfsDevice::open`], set up as `args` says.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::open`], and those of [`Zfs::from_device`].
    pub fn open_with(args: &OpenArgs<'_>) -> Result<Self, Error> {
        Self::from_device(ZfsDevice::open()?, args)
    }

    /// Wraps a device opened some other way, set up as `args` says.
    ///
    /// # Errors
    ///
    /// [`Error::Ioctl`] with [`BadName`](truenas_zfs_ioctl::Error::BadName) for a history prefix with a NUL byte,
    /// which no line could carry to the kernel, as truenas_pylibzfs refuses it.
    pub fn from_device(device: ZfsDevice, args: &OpenArgs<'_>) -> Result<Self, Error> {
        if let Some(prefix) = args.history_prefix.filter(|prefix| prefix.contains('\0')) {
            return Err(truenas_zfs_ioctl::Error::BadName(prefix.to_owned()).into());
        }
        Ok(Self {
            device,
            history: args.history_prefix.map(str::to_owned),
            altroots: Mutex::default(),
            mounts: Mutex::default(),
        })
    }

    /// What goes in front of the lines the handle logs to pools' histories, or `None` when it logs none.
    pub fn history_prefix(&self) -> Option<&str> {
        self.history.as_deref()
    }

    /// Logs a call's line after the history prefix. The kernel logs it to the pool of this thread's last successful
    /// ioctl among those that may log, which are the ones that change a resource or pool (`zfs_ioc_log_history`,
    /// `module/zfs/zfs_ioctl.c`). So a call logs right after its last ioctl.
    pub(crate) fn log(&self, line: impl FnOnce() -> String) -> Result<(), Error> {
        let Some(prefix) = &self.history else {
            return Ok(());
        };
        let message = log::line(prefix, &line());
        self.device
            .log_history(&message)
            .map_err(|source| Error::HistoryNotLogged { message, source })
    }

    /// The device, for the ioctls themselves.
    pub fn device(&self) -> &ZfsDevice {
        &self.device
    }

    /// The release of the loaded module.
    pub fn version(&self) -> &ModuleVersion {
        self.device.version()
    }

    /// The pool features the loaded module supports, as [`ZfsDevice::supported_pool_features`] reads them.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::supported_pool_features`].
    pub fn supported_pool_features(&self) -> Result<Vec<PoolFeature>, Error> {
        Ok(self.device.supported_pool_features()?)
    }

    /// The properties of a class that the loaded module supports, as [`ZfsDevice::supported_properties`] reads
    /// them.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::supported_properties`].
    pub fn supported_properties(&self, class: PropertyClass) -> Result<Vec<PropertyInfo>, Error> {
        Ok(self.device.supported_properties(class)?)
    }

    #[cfg(any(test, feature = "__fuzz"))]
    pub(crate) fn fake(
        f: impl Fn(
            truenas_zfs_ioctl::Ioc,
            &mut truenas_zfs_ioctl::testing::ZfsCmd,
            &[u8],
            &mut [u8],
        ) -> Result<(), truenas_zfs_ioctl::Errno>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self::fake_logging(None, f)
    }

    #[cfg(any(test, feature = "__fuzz"))]
    pub(crate) fn fake_logging(
        history_prefix: Option<&str>,
        f: impl Fn(
            truenas_zfs_ioctl::Ioc,
            &mut truenas_zfs_ioctl::testing::ZfsCmd,
            &[u8],
            &mut [u8],
        ) -> Result<(), truenas_zfs_ioctl::Errno>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        let device = truenas_zfs_ioctl::testing::fake(move |ioc, cmd, src, dst| {
            if ioc == truenas_zfs_ioctl::Ioc::PoolGetProps {
                let named = truenas_nvpair::NvList::unpack(src).unwrap();
                assert!(named.is_empty(), "a pool read asks for a slow property: {named:?}");
            }
            f(ioc, cmd, src, dst)
        });
        Self::from_device(device, &OpenArgs { history_prefix }).expect("a prefix without NUL")
    }

    /// [`support_only`](truenas_zfs_ioctl::testing::support_only) for the feature of this name.
    #[cfg(test)]
    pub(crate) fn support_only(&mut self, name: &str) -> truenas_ros::TempDir {
        let feature = crate::features().iter().find(|feature| feature.name == name).unwrap();
        truenas_zfs_ioctl::testing::support_only(&mut self.device, feature.guid, name)
    }
}
