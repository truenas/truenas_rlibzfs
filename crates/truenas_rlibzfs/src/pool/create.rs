// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvValue;
use truenas_zfs_ioctl::{Errno, PoolCreateArgs, PoolDestroyArgs, ROOT_DATASET_PROPS};

use super::set::{cachefile_rule, compatible_features, pool_rule};
use super::vdevs::{PoolRefusal, PoolVdevs, VdevClass, VdevRefusal, check_new_vdevs, new_vdev_tree, pool_refused};
use crate::error::Error;
use crate::features::features;
use crate::pool::SPA_VERSION_BEFORE_FEATURES;
use crate::props::set::{Changes, ZFS_MAXPROPLEN, encode_new, is_user_name, refused, text_value};
use crate::props::{NewValue, PoolProp, PropertyRefusal, ZfsProp};
use crate::resource::create::{put_new, root_dataset_props};
use crate::resource::encryption::NewEncryption;
use crate::resource::mount::not_mounted;
use crate::resource::name::pool_name_error;
use crate::zfs::Zfs;
use crate::zfs::log;

/// What [`Zfs::create_pool`] creates: a pool of [`CreatePoolArgs::vdevs`], with the properties
/// [`CreatePoolArgs::set`] took, the features [`CreatePoolArgs::feature`] changed, and a root dataset with those
/// [`CreatePoolArgs::set_root_dataset`] took.
#[derive(Clone, Debug)]
pub struct CreatePoolArgs<'a> {
    /// The new pool's name.
    pub name: &'a str,
    /// Its vdevs.
    pub vdevs: PoolVdevs<'a>,
    /// The key that makes the root dataset an encryption root, or `None` for a pool with no encryption at its root.
    pub encryption: Option<NewEncryption<'a>>,
    /// Whether the vdevs are created without truenas_pylibzfs's checks of its policy, as with its `force`: the
    /// fewest devices of a storage vdev, the widest mirror and raidz, storage vdevs alike in type and width, and
    /// redundancy for the special and dedup vdevs where the storage vdevs have some.
    pub force: bool,
    /// Whether everything is checked and nothing created, as with truenas_pylibzfs's `dry_run`: no device is read,
    /// and nothing is sent to the kernel or logged.
    pub dry_run: bool,
    /// Whether the root dataset is mounted once the pool is created and logged, as `zpool create` mounts it: only
    /// with `canmount=on`, and not at a `mountpoint` of `none` or `legacy`.
    pub mount: bool,
    changes: Changes,
    features: Vec<(&'static str, bool)>,
    root: Changes,
}

impl<'a> CreatePoolArgs<'a> {
    /// A pool of `vdevs` with no property, feature or root dataset property of its own given yet, which enables
    /// every feature the loaded module supports.
    pub fn new(name: &'a str, vdevs: PoolVdevs<'a>) -> Self {
        Self {
            name,
            vdevs,
            encryption: None,
            force: false,
            dry_run: false,
            mount: false,
            changes: Changes::default(),
            features: Vec::new(),
            root: Changes::default(),
        }
    }

    /// Adds a pool property to set at creation, by the name of a [`PoolProp`] or of a user property, replacing what
    /// was given for it before, with values as for [`SetPoolPropertiesArgs::set`](crate::SetPoolPropertiesArgs::set).
    /// It takes `altroot`, an absolute path, which is set only at creation and import. An `ashift` other than 0 is
    /// given to each new leaf vdev too, as `zpool create` gives it, since the kernel takes a vdev's `ashift` from its
    /// configuration alone, and only stores the property. A `version` makes a pool without feature flags, as
    /// `zpool create` makes it, with no feature enabled.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for `readonly`, which is set only at import, `bootfs`, which cannot be set at
    /// creation, an `altroot` that is not an absolute path, a `version` other than 1 to 28, since the kernel
    /// refuses one of feature flags at creation, and what
    /// [`SetPoolPropertiesArgs::set`](crate::SetPoolPropertiesArgs::set) refuses.
    pub fn set(&mut self, property: impl AsRef<str>, value: impl Into<NewValue>) -> Result<&mut Self, Error> {
        let name = property.as_ref();
        let value = match PoolProp::from_name(name) {
            Some(PoolProp::Readonly) => Err(PropertyRefusal::ImportOnly),
            Some(PoolProp::Bootfs) => Err(PropertyRefusal::BadValue("cannot be set at creation")),
            Some(prop) => encode_new(prop, value.into()).and_then(|value| create_rule(self.name, prop, value)),
            None if is_user_name(name) => text_value(value.into(), Some(ZFS_MAXPROPLEN)),
            None => Err(PropertyRefusal::Unknown),
        }
        .map_err(|reason| refused(name, reason))?;
        self.changes.put(name, value);
        Ok(self)
    }

    /// Enables a feature (`true`), or leaves it disabled (`false`), by its short name such as `zstd_compress`,
    /// replacing what was given for it before. Without it, a feature is enabled when the loaded module supports it,
    /// the `compatibility` property, if it is set, allows it, and no `version` is set, as `zpool create` enables
    /// them. The kernel refuses a feature that the module does not have.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for a name that no feature of the ZFS tree has.
    pub fn feature(&mut self, feature: &str, enabled: bool) -> Result<&mut Self, Error> {
        let Some(known) = features().iter().find(|known| known.name == feature) else {
            return Err(refused(&format!("feature@{feature}"), PropertyRefusal::Unknown));
        };
        self.features.retain(|(name, _)| *name != known.name);
        self.features.push((known.name, enabled));
        Ok(self)
    }

    /// Adds a property of the root dataset, a filesystem, to set at creation, as for
    /// [`CreateResourceArgs::set`](crate::CreateResourceArgs::set).
    ///
    /// # Errors
    ///
    /// Those of [`CreateResourceArgs::set`](crate::CreateResourceArgs::set).
    pub fn set_root_dataset(
        &mut self,
        property: impl AsRef<str>,
        value: impl Into<NewValue>,
    ) -> Result<&mut Self, Error> {
        put_new(&mut self.root, property.as_ref(), value.into())?;
        Ok(self)
    }

    fn enabled_features(&self, supported: Option<&[String]>, compat: Option<&[bool]>) -> Vec<bool> {
        let legacy = self.changes.get(PoolProp::Version.name()).is_some();
        let mut enabled: Vec<bool> = features()
            .iter()
            .enumerate()
            .map(|(at, feature)| {
                !legacy
                    && supported.is_none_or(|guids| crate::features::supported(guids, feature.guid))
                    && compat.is_none_or(|allowed| allowed[at])
            })
            .collect();
        for (name, on) in &self.features {
            let at = features()
                .iter()
                .position(|feature| feature.name == *name)
                .expect("a feature of the table");
            enabled[at] = *on;
        }
        enabled
    }
}

fn create_rule(pool: &str, prop: PoolProp, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    match (prop, &value) {
        (PoolProp::Altroot, NewValue::Text(root)) if !root.starts_with('/') => {
            Err(PropertyRefusal::BadValue("must be an absolute path"))
        }
        (PoolProp::Version, NewValue::Number(version)) if !(1..=SPA_VERSION_BEFORE_FEATURES).contains(version) => Err(
            PropertyRefusal::BadValue("must be from 1 to 28 for a new pool, which without it has feature flags"),
        ),
        _ => pool_rule(pool, prop, value),
    }
}

/// What [`Zfs::destroy_pool`] destroys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DestroyPoolArgs<'a> {
    /// The pool.
    pub name: &'a str,
    /// Whether each mount of its resources in the caller's mount namespace is unmounted first, as `zpool destroy`
    /// unmounts them. Without it a mount refuses the call.
    pub unmount: bool,
}

impl Zfs {
    /// Creates a pool and its root dataset (`ZFS_IOC_POOL_CREATE`), as truenas_pylibzfs's `create_pool` creates
    /// them, after its checks of the vdevs (`py_zfs_pool_create.c`) and those of `zpool_create`
    /// (`lib/libzfs/libzfs_pool.c`): that the name is one libzfs gives a new pool, that each property is one that
    /// can be set at creation, with the root dataset's under the rules of [`Zfs::create_resource`], and that a
    /// `compatibility` or `cachefile` file can be had, as for [`Zfs::set_pool_properties`].
    ///
    /// The vdev tree is built as truenas_pylibzfs builds it: the storage vdevs, then the log vdevs marked as such,
    /// the special and dedup vdevs with their allocation class, and the spares and cache devices beside them. A
    /// disk's `whole_disk` says whether it is a whole disk and not a partition, as libzfs finds it, read here from
    /// sysfs. A dRAID's redundancy groups are worked out as `zpool create` works them out.
    ///
    /// A key is checked and made as for [`Zfs::create_resource`], and the root's `encryption` is `on` unless it is
    /// set, which needs the `encryption` feature. Once the pool is created, it logs `zpool create <name>` to the
    /// pool's history, and then mounts the root dataset with [`CreatePoolArgs::mount`]. It shares nothing.
    ///
    /// # Errors
    ///
    /// [`Error::PoolRefused`] for a bad name, which it checks first, for the vdevs that truenas_pylibzfs refuses, and
    /// for special or dedup vdevs when the `allocation_classes` feature is not to be enabled.
    /// [`Error::PropertyRefused`] for a `compatibility` or `cachefile` as for [`Zfs::set_pool_properties`], for an
    /// enabled feature or a `compatibility` other than `legacy` with a `version`, as `zpool create` refuses them,
    /// for `encryption` when the `encryption` feature is not to be enabled, and for the root dataset's properties as
    /// for [`Zfs::create_resource`], with a cipher refused without a key. Those of [`Zfs::change_encryption_key`]
    /// for the key. All of these come before anything is sent. [`Error::Ioctl`] with `EEXIST` when a pool has the
    /// name, `EBUSY` for a device in use or given twice, `EOVERFLOW` for a device smaller than 64 MiB, `EINVAL` for
    /// a configuration or property the kernel refuses, such as a path that is not absolute, a device that is not
    /// there or a feature the module does not have, and `EPERM` without the privilege. [`Error::NotMounted`] when
    /// the root dataset could not be mounted, and [`Error::HistoryNotLogged`] when the line could not be logged.
    pub fn create_pool(&self, args: &CreatePoolArgs<'_>) -> Result<(), Error> {
        let name = args.name;
        if let Some(why) = pool_name_error(name, true) {
            return Err(pool_refused(name, PoolRefusal::BadName(why)));
        }
        check_new_vdevs(name, &args.vdevs, args.force)?;
        let text = |prop: PoolProp| match args.changes.get(prop.name()) {
            Some(NewValue::Text(text)) => Some(text.as_str()),
            _ => None,
        };
        let compat = text(PoolProp::Compatibility)
            .map(compatible_features)
            .transpose()
            .map_err(|reason| refused(PoolProp::Compatibility.name(), reason))?;
        if let Some(path) = text(PoolProp::Cachefile) {
            cachefile_rule(path).map_err(|reason| refused(PoolProp::Cachefile.name(), reason))?;
        }
        if args.changes.get(PoolProp::Version.name()).is_some() {
            if let Some((feature, _)) = args.features.iter().find(|(_, on)| *on) {
                return Err(refused(
                    &format!("feature@{feature}"),
                    PropertyRefusal::BadValue("cannot be enabled in a pool given a version"),
                ));
            }
            if text(PoolProp::Compatibility).is_some_and(|names| names != "legacy") {
                return Err(refused(
                    PoolProp::Compatibility.name(),
                    PropertyRefusal::BadValue("must be legacy in a pool given a version"),
                ));
            }
        }
        let supported = self.device().supported_pool_feature_guids().ok();
        let enabled = args.enabled_features(supported.as_deref(), compat.as_deref());
        let enabled_feature = |name: &str| {
            features()
                .iter()
                .zip(&enabled)
                .any(|(feature, on)| feature.name == name && *on)
        };
        if args.encryption.is_some() && !enabled_feature("encryption") {
            return Err(refused(
                ZfsProp::Encryption.name(),
                PropertyRefusal::BadValue("needs the pool's encryption feature"),
            ));
        }
        if !enabled_feature("allocation_classes") {
            for (class, specs) in [
                (VdevClass::Special, &args.vdevs.special),
                (VdevClass::Dedup, &args.vdevs.dedup),
            ] {
                if !specs.is_empty() {
                    return Err(pool_refused(
                        name,
                        PoolRefusal::Vdev {
                            class,
                            index: 0,
                            reason: VdevRefusal::NoAllocationClasses,
                        },
                    ));
                }
            }
        }
        let (root, key) = root_dataset_props(name, &args.root, args.encryption.as_ref())?;
        if args.dry_run {
            return Ok(());
        }
        let ashift = match args.changes.get(PoolProp::Ashift.name()) {
            Some(NewValue::Number(ashift)) => *ashift,
            _ => 0,
        };
        let config = new_vdev_tree(&args.vdevs, ashift);
        let mut props = truenas_nvpair::NvList::new();
        for (feature, _) in features().iter().zip(&enabled).filter(|(_, on)| **on) {
            props
                .push(&format!("feature@{}", feature.name), 0u64)
                .expect("a short name");
        }
        props.extend(args.changes.to_nvlist()?);
        if !root.is_empty() {
            props
                .push(ROOT_DATASET_PROPS, NvValue::Nvlist(root))
                .expect("a short name");
        }
        self.device().pool_create(&PoolCreateArgs {
            name,
            config: &config,
            props: Some(&props),
            key: key.as_ref(),
        })?;
        let logged = self.log(|| format!("zpool create {name}"));
        if args.mount {
            self.mount_new(name).map_err(|e| not_mounted(name, e))?;
        }
        logged
    }

    /// Destroys a pool (`ZFS_IOC_POOL_DESTROY`), as `zpool destroy` does. With [`DestroyPoolArgs::unmount`] each mount
    /// of its resources is unmounted first, deepest first, and the mount point directory of each filesystem unmounted
    /// that took it from its parent or had the default is removed, as `zpool_disable_datasets` does
    /// (`lib/libzfs/libzfs_mount.c`), here with the mounts of the root's snapshots too. Without it a mount refuses the
    /// call before the kernel is asked, because the kernel logs the destroy to the pool's history before it refuses it
    /// (`zfs_ioc_pool_destroy`, `module/zfs/zfs_ioctl.c`). A pool the kernel cannot open can be destroyed too. It logs
    /// `zpool destroy <name>` to the pool's history with the destroy itself, as truenas_pylibzfs logs it.
    ///
    /// # Errors
    ///
    /// [`Error::PoolRefused`] for a name no pool can have, and with [`PoolRefusal::Mounted`] when a resource of the
    /// pool is mounted unless [`DestroyPoolArgs::unmount`]. [`Error::Unmount`] for a mount that could not be unmounted,
    /// with those before it unmounted, and nothing destroyed. [`Error::NoSuchPool`] when no imported pool has the name,
    /// and [`Error::Ioctl`] with `EBUSY` while one of its resources is open, such as a volume, or mounted in another
    /// mount namespace, and `EPERM` without the privilege.
    pub fn destroy_pool(&self, args: &DestroyPoolArgs<'_>) -> Result<(), Error> {
        let name = args.name;
        self.release_pool(name, args.unmount)?;
        let history = self
            .history_prefix()
            .map(|prefix| log::line(prefix, &format!("zpool destroy {name}")));
        let destroy = PoolDestroyArgs {
            pool: name,
            history: history.as_deref(),
        };
        match self.device().pool_destroy(&destroy) {
            Err(e) if e.errno() == Some(Errno::ENOENT) => Err(Error::NoSuchPool(name.to_owned())),
            done => Ok(done?),
        }
    }

    /// Checks the name of a pool that is to be destroyed or exported, and unmounts its resources or refuses it.
    pub(super) fn release_pool(&self, name: &str, unmount: bool) -> Result<(), Error> {
        if let Some(why) = pool_name_error(name, false) {
            return Err(pool_refused(name, PoolRefusal::BadName(why)));
        }
        self.unmount_pool(name, unmount)
    }
}

#[cfg(test)]
mod tests;
