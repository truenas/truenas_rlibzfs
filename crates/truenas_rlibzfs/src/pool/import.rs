// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::fmt;

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{Errno, ImportFlags, PoolExportArgs, PoolImportArgs};

use super::config::{PoolConfig, PoolState, Vdev};
use super::search::ImportablePool;
use super::set::{cachefile_rule, compatible_features, pool_rule};
use super::status::{MMP_STATE_ACTIVE, MMP_STATE_INACTIVE, MMP_STATE_NO_HOSTID, system_hostid};
use super::vdevs::{PoolRefusal, pool_refused};
use super::{LoadInfo, SPA_VERSION_BEFORE_FEATURES, SPA_VERSION_FEATURES, SPA_VERSION_INITIAL};
use crate::error::Error;
use crate::props::set::{Changes, ZFS_MAXPROPLEN, encode, is_user_name, refused, text_value};
use crate::props::{NewValue, PoolProp, PropertyRefusal};
use crate::resource::name::pool_name_error;
use crate::zfs::{Zfs, log};

/// The longest `comment` (`ZPROP_MAX_COMMENT`, `include/sys/fs/zfs.h`).
const MAX_COMMENT: usize = 32;

/// Why a pool could not be imported, in the cases that `zpool import` tells apart, with its words for them
/// (`do_import`, `cmd/zpool/zpool_main.c`, and `zpool_import_props`, `lib/libzfs/libzfs_pool.c`).
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, PartialEq)]
pub enum ImportError {
    /// ZFS has no on-disk version of the number ("pool is formatted using an unsupported ZFS version").
    UnsupportedVersion(u64),
    /// The pool uses features that the module does not have ("This pool uses the following feature(s) not supported by
    /// this system").
    UnsupportedFeatures {
        /// What each feature does, which can be empty, by its GUID.
        features: BTreeMap<String, String>,
        /// Whether only a write to the pool needs them, so that the pool can be imported with `readonly` on.
        readonly: bool,
    },
    /// The pool was not exported, and this host is not the one that had it imported ("pool was previously in use from
    /// another system"). It is imported with [`ImportPoolArgs::force`].
    OtherHost {
        /// The id of the host, 0 if it had none.
        hostid: u64,
        /// The name of the host.
        hostname: Option<String>,
        /// When the pool was last written to, in seconds since the epoch.
        timestamp: Option<u64>,
    },
    /// The pool has `multihost` on, and another host has it imported ("pool is imported on host").
    ActiveOnHost {
        /// The id of the host.
        hostid: u64,
        /// The name of the host.
        hostname: Option<String>,
    },
    /// The pool has `multihost` on, which needs a host id, and this host has none ("the system's hostid is not set").
    NoHostid,
    /// The pool has `multihost` on, and its claim could not be written to a device that its configuration expects
    /// ("the multihost claim could not be written to a device the pool configuration expects to be present"). For a
    /// device that is gone for good, zpool names `zhack mmp reclaim` as the way out.
    ClaimDeviceMissing,
    /// The pool has `multihost` on, and its claim could not be written to a device ("I/O errors occurred while writing
    /// the multihost claim").
    ClaimWriteFailed,
    /// These log devices are missing ("The devices below are missing or corrupted"). The pool is imported without what
    /// they hold with [`ImportPoolArgs::allow_missing_log`].
    MissingLog(Vec<Vdev>),
    /// A pool has the name, or the pool is imported already under another ("pool or dataset exists").
    Exists,
    /// A device of the pool cannot be written ("one or more devices is read only").
    ReadOnlyDevice,
    /// A device of the pool is in use ("one or more devices are already in use").
    DeviceInUse,
    /// With the pool's new name, the name of one of its resources would be too long ("new name of at least one dataset
    /// is longer than the maximum allowable length").
    NameTooLong,
    /// The kernel cannot use the pool's configuration ("invalid vdev configuration").
    BadConfig,
    /// The kernel failed the import in another way, such as with `EIO` or `ECKSUM` for a damaged pool.
    Failed {
        /// The error number.
        errno: Errno,
        /// What the kernel learned while it tried to load the pool, such as in `rewind_info` what an import that
        /// rewinds the pool would lose.
        load_info: Option<NvList>,
    },
}

impl ImportError {
    fn new(errno: Errno, config: Option<&NvList>) -> Self {
        let load_info = match config.and_then(|config| config.get("load_info")) {
            Some(NvValue::Nvlist(info)) => Some(info),
            _ => None,
        };
        let known = match errno {
            Errno::ENOTSUP => unsupported_features(load_info),
            Errno::EREMOTEIO => multihost_error(load_info),
            Errno::ENXIO => missing_log(load_info),
            Errno::EEXIST => Some(Self::Exists),
            Errno::EROFS => Some(Self::ReadOnlyDevice),
            Errno::EBUSY => Some(Self::DeviceInUse),
            Errno::ENAMETOOLONG => Some(Self::NameTooLong),
            Errno::EINVAL => Some(Self::BadConfig),
            _ => None,
        };
        known.unwrap_or_else(|| Self::Failed {
            errno,
            load_info: load_info.cloned(),
        })
    }

    /// The error number of the kernel, or the one that it would return for what the call refused first. `None` for
    /// [`ImportError::OtherHost`], which the kernel does not check.
    pub fn errno(&self) -> Option<Errno> {
        Some(match self {
            Self::UnsupportedVersion(_) | Self::UnsupportedFeatures { .. } => Errno::ENOTSUP,
            Self::OtherHost { .. } => return None,
            Self::ActiveOnHost { .. } | Self::NoHostid | Self::ClaimDeviceMissing | Self::ClaimWriteFailed => {
                Errno::EREMOTEIO
            }
            Self::MissingLog(_) => Errno::ENXIO,
            Self::Exists => Errno::EEXIST,
            Self::ReadOnlyDevice => Errno::EROFS,
            Self::DeviceInUse => Errno::EBUSY,
            Self::NameTooLong => Errno::ENAMETOOLONG,
            Self::BadConfig => Errno::EINVAL,
            Self::Failed { errno, .. } => *errno,
        })
    }
}

fn unsupported_features(load_info: Option<&NvList>) -> Option<ImportError> {
    let info = load_info?;
    let Some(NvValue::Nvlist(unsupported)) = info.get("unsup_feat") else {
        return None;
    };
    let features = unsupported.iter().map(|feature| {
        let description = match feature.value() {
            NvValue::String(text) => text.to_string_lossy().into_owned(),
            _ => String::new(),
        };
        (feature.name().to_string_lossy().into_owned(), description)
    });
    Some(ImportError::UnsupportedFeatures {
        features: features.collect(),
        readonly: info.contains("can_rdonly"),
    })
}

fn multihost_error(load_info: Option<&NvList>) -> Option<ImportError> {
    let result = match load_info?.get("mmp_result") {
        Some(&NvValue::Uint32(result)) => i32::try_from(result).ok().map(Errno),
        _ => None,
    };
    match result {
        Some(Errno::ENODEV) => Some(ImportError::ClaimDeviceMissing),
        Some(Errno::EIO) => Some(ImportError::ClaimWriteFailed),
        _ => multihost_state(LoadInfo(load_info)),
    }
}

/// Why the multihost check keeps a pool from being imported, if it does.
fn multihost_state(info: LoadInfo<'_>) -> Option<ImportError> {
    match info.number("mmp_state")? {
        MMP_STATE_ACTIVE => Some(ImportError::ActiveOnHost {
            hostid: info.number("mmp_hostid").unwrap_or(0),
            hostname: info.text("mmp_hostname"),
        }),
        MMP_STATE_NO_HOSTID => Some(ImportError::NoHostid),
        _ => None,
    }
}

/// The log devices that `spa_check_for_missing_logs` found missing (`module/zfs/spa.c`).
fn missing_log(load_info: Option<&NvList>) -> Option<ImportError> {
    let Some(NvValue::Nvlist(missing)) = load_info?.get("missing_vdevs") else {
        return None;
    };
    let Some(NvValue::NvlistArray(vdevs)) = missing.get("children") else {
        return None;
    };
    Some(ImportError::MissingLog(
        vdevs.iter().filter_map(Vdev::of_label).collect(),
    ))
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let host = |hostname: &Option<String>, hostid: &u64| {
            let name = hostname.as_deref().unwrap_or("<unknown>");
            format!("{name} (hostid={hostid:x})")
        };
        match self {
            Self::UnsupportedVersion(version) => write!(f, "it has the unsupported on-disk version {version}"),
            Self::UnsupportedFeatures { features, readonly } => {
                let guids: Vec<&str> = features.keys().map(String::as_str).collect();
                write!(f, "it uses features this system does not support: {}", guids.join(", "))?;
                match readonly {
                    true => f.write_str("; it can be imported read-only"),
                    false => Ok(()),
                }
            }
            Self::OtherHost { hostid, hostname, .. } => {
                write!(f, "it was last in use on {} and not exported", host(hostname, hostid))
            }
            Self::ActiveOnHost { hostid, hostname } => write!(f, "it is imported on {}", host(hostname, hostid)),
            Self::NoHostid => f.write_str("it has multihost on, and this system has no host id"),
            Self::ClaimDeviceMissing => {
                f.write_str("the multihost claim could not be written to a device that should be present")
            }
            Self::ClaimWriteFailed => f.write_str("the multihost claim could not be written to a device"),
            Self::MissingLog(vdevs) => {
                let devices = vdevs.iter().flat_map(Vdev::iter).filter(|vdev| vdev.is_leaf());
                write!(f, "{} of its log devices are missing", devices.count())
            }
            Self::Exists => f.write_str("a pool has the name, or it is imported already"),
            Self::ReadOnlyDevice => f.write_str("one or more of its devices are read-only"),
            Self::DeviceInUse => f.write_str("one or more of its devices are in use"),
            Self::NameTooLong => f.write_str("a resource's name would be too long with the new name"),
            Self::BadConfig => f.write_str("its configuration is not valid"),
            Self::Failed { errno, .. } => errno.fmt(f),
        }
    }
}

/// The error of an ioctl that tried to load a pool that is not imported.
pub(super) fn import_failed(pool: &str, error: truenas_zfs_ioctl::Error) -> Error {
    let reason = match error {
        truenas_zfs_ioctl::Error::ImportFailed { errno, config } => ImportError::new(errno, Some(&config)),
        truenas_zfs_ioctl::Error::Failed { errno, .. } => ImportError::new(errno, None),
        other => return other.into(),
    };
    refuse_import(pool, reason)
}

fn refuse_import(pool: &str, reason: ImportError) -> Error {
    Error::Import {
        pool: pool.to_owned(),
        reason,
    }
}

/// The name that [`Zfs::import_pool`] gives a pool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ImportName<'a> {
    /// The name that the pool has.
    #[default]
    Unchanged,
    /// A new name, which the pool keeps, as with `zpool import <pool> <newpool>`.
    New(&'a str),
    /// A name that the pool has until it is exported, as with `zpool import -t`. The pool's devices and cache file keep
    /// the name that it had. `zpool import -t` also keeps the pool in no cache file by default, which takes a
    /// `cachefile` of `none` here.
    Temporary(&'a str),
}

impl<'a> ImportName<'a> {
    fn new_name(self) -> Option<&'a str> {
        match self {
            Self::Unchanged => None,
            Self::New(name) | Self::Temporary(name) => Some(name),
        }
    }
}

/// How [`Zfs::import_pool`] imports a pool, with the properties that [`ImportPoolArgs::set`] took and the features that
/// [`ImportPoolArgs::enable_feature`] took.
#[derive(Clone, Debug)]
pub struct ImportPoolArgs<'a> {
    /// The pool, as [`Zfs::importable_pools`] found it.
    pub pool: &'a ImportablePool,
    /// The name to import it under.
    pub name: ImportName<'a>,
    /// Whether a pool that another host had imported and did not export is imported too, as with `zpool import -f`.
    /// Two hosts that have a pool imported destroy it. The kernel still refuses a pool with `multihost` on that another
    /// host uses.
    pub force: bool,
    /// Whether a pool whose log devices are missing is imported without what they hold, as with `zpool import -m`. That
    /// can be the last seconds of synchronous writes.
    pub allow_missing_log: bool,
    changes: Changes,
}

impl<'a> ImportPoolArgs<'a> {
    /// An import of `pool` under its name with no property of its own given yet.
    pub fn new(pool: &'a ImportablePool) -> Self {
        Self {
            pool,
            name: ImportName::default(),
            force: false,
            allow_missing_log: false,
            changes: Changes::default(),
        }
    }

    /// Adds a pool property to set as the pool is imported, by the name of a [`PoolProp`] or of a user property,
    /// replacing what was given for it before, with values as for
    /// [`SetPoolPropertiesArgs::set`](crate::SetPoolPropertiesArgs::set). It takes `altroot`, an absolute path, and
    /// `readonly`, which last until the pool is exported. A pool given an `altroot` is kept in no cache file unless
    /// `cachefile` is given too (`spa_add`, `module/zfs/spa_misc.c`).
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for `bootfs`, which cannot be set at import, an `altroot` that is not an absolute
    /// path, a `version` that is older than the pool's or newer than 28, a `comment` longer than 32 bytes, and what
    /// [`SetPoolPropertiesArgs::set`](crate::SetPoolPropertiesArgs::set) refuses.
    pub fn set(&mut self, property: impl AsRef<str>, value: impl Into<NewValue>) -> Result<&mut Self, Error> {
        let name = property.as_ref();
        let value = match PoolProp::from_name(name) {
            Some(PoolProp::Bootfs) => Err(PropertyRefusal::BadValue("cannot be set at import")),
            Some(prop) => encode(prop, value.into()).and_then(|value| import_rule(self.pool.config(), prop, value)),
            None if is_user_name(name) => text_value(value.into(), Some(ZFS_MAXPROPLEN)),
            None => Err(PropertyRefusal::Unknown),
        }
        .map_err(|reason| refused(name, reason))?;
        self.changes.put(name, value);
        Ok(self)
    }

    /// Adds a feature to enable as the pool is imported, by its short name such as `zstd_compress`.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for a name that holds `@` or a NUL byte.
    pub fn enable_feature(&mut self, feature: &str) -> Result<&mut Self, Error> {
        let name = format!("feature@{feature}");
        if feature.contains(['@', '\0']) {
            return Err(refused(&name, PropertyRefusal::Unknown));
        }
        self.changes.put(&name, NewValue::Number(0));
        Ok(self)
    }

    fn is_on(&self, prop: PoolProp) -> bool {
        self.changes.get(prop.name()) == Some(&NewValue::Number(1))
    }
}

fn import_rule(config: &PoolConfig, prop: PoolProp, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    match (prop, &value) {
        (PoolProp::Altroot, NewValue::Text(root)) if !root.starts_with('/') => {
            Err(PropertyRefusal::BadValue("must be an absolute path"))
        }
        (PoolProp::Version, NewValue::Number(version))
            if !(config.version..=SPA_VERSION_BEFORE_FEATURES).contains(version) =>
        {
            Err(PropertyRefusal::BadValue("must be from the pool's own version to 28"))
        }
        (PoolProp::Comment, NewValue::Text(comment)) if comment.len() > MAX_COMMENT => Err(PropertyRefusal::TooLong),
        _ => pool_rule(&config.name, prop, value),
    }
}

/// Why `zpool import` refuses to import a pool without `-f` (`zfs_force_import_required`, `cmd/zpool/zpool_main.c`).
fn host_refusal(own: u64, config: &PoolConfig) -> Option<ImportError> {
    let info = LoadInfo::of(config);
    let hostid = info.number("hostid").or(config.hostid).unwrap_or(0);
    let foreign = config.state != PoolState::Exported && hostid != own;
    let in_doubt = info
        .number("mmp_state")
        .is_some_and(|state| state != MMP_STATE_INACTIVE);
    if !foreign && !in_doubt {
        return None;
    }
    Some(multihost_state(info).unwrap_or_else(|| ImportError::OtherHost {
        hostid,
        hostname: info.text("hostname").or_else(|| config.hostname.clone()),
        timestamp: config.timestamp,
    }))
}

/// What [`Zfs::export_pool`] exports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExportPoolArgs<'a> {
    /// The pool.
    pub name: &'a str,
    /// Whether each mount of its resources in the caller's mount namespace is unmounted first, as `zpool export`
    /// unmounts them. Without it a mount refuses the call.
    pub unmount: bool,
    /// Whether it is exported though it uses a hot spare that it shares with another pool, as `zpool export -f` exports
    /// it.
    pub force: bool,
}

impl Zfs {
    /// Imports a pool that [`Zfs::importable_pools`] found (`ZFS_IOC_POOL_IMPORT`), as `zpool import -N` does after
    /// its checks (`do_import`, `cmd/zpool/zpool_main.c`, and `zpool_import_props`, `lib/libzfs/libzfs_pool.c`). It
    /// mounts nothing and loads no key. Then it logs `zpool import <pool>` to the pool's history, with the name that
    /// the pool had, unless it imported the pool read-only.
    ///
    /// truenas_pylibzfs's `import_pool` does not refuse the pool of another host as this call does without
    /// [`ImportPoolArgs::force`].
    ///
    /// # Errors
    ///
    /// Before anything is sent, [`Error::PoolRefused`] for a new name that libzfs gives no pool, and
    /// [`Error::PropertyRefused`] for a `compatibility` or `cachefile` as for [`Zfs::set_pool_properties`], for
    /// `multihost` on a host without a host id, for a feature that the module does not have or that is given with a
    /// `version`, and for any property but `altroot`, `cachefile` and `readonly` when `readonly` is on, since the
    /// kernel would set none of them and not say so. [`Error::Import`] with [`ImportError::UnsupportedVersion`], and
    /// without [`ImportPoolArgs::force`], with [`ImportError::OtherHost`], [`ImportError::ActiveOnHost`] or
    /// [`ImportError::NoHostid`], from what the search found.
    ///
    /// [`Error::Import`] with any other [`ImportError`] when the kernel fails the import, which leaves the pool as it
    /// was, except for what its load wrote. [`Error::Ioctl`] with
    /// [`BadReply`](truenas_zfs_ioctl::Error::BadReply) when the kernel's answer does not say whether it imported the
    /// pool. [`Error::HistoryNotLogged`] when the pool was imported but the line could not be logged.
    pub fn import_pool(&self, args: &ImportPoolArgs<'_>) -> Result<(), Error> {
        self.import_pool_on(system_hostid(), args)
    }

    fn import_pool_on(&self, hostid: u64, args: &ImportPoolArgs<'_>) -> Result<(), Error> {
        let config = args.pool.config();
        let own_name = config.name.as_str();
        if let Some(name) = args.name.new_name()
            && let Some(why) = pool_name_error(name, true)
        {
            return Err(pool_refused(name, PoolRefusal::BadName(why)));
        }
        self.check_import_properties(hostid, args)?;
        let known = SPA_VERSION_INITIAL..=SPA_VERSION_BEFORE_FEATURES;
        if !known.contains(&config.version) && config.version != SPA_VERSION_FEATURES {
            return Err(refuse_import(own_name, ImportError::UnsupportedVersion(config.version)));
        }
        if !args.force
            && let Some(reason) = host_refusal(hostid, config)
        {
            return Err(refuse_import(own_name, reason));
        }
        let mut flags = ImportFlags::empty();
        flags.set(ImportFlags::TEMP_NAME, matches!(args.name, ImportName::Temporary(_)));
        flags.set(ImportFlags::MISSING_LOG, args.allow_missing_log);
        let props = args.changes.to_nvlist()?;
        let name = args.name.new_name().unwrap_or(own_name);
        let imported = self.device().pool_import(&PoolImportArgs {
            name,
            guid: config.guid,
            config: &args.pool.raw,
            props: (!props.is_empty()).then_some(&props),
            flags,
        });
        self.forget_altroot(name);
        imported.map_err(|e| import_failed(own_name, e))?;
        if args.is_on(PoolProp::Readonly) {
            return Ok(());
        }
        self.log(|| format!("zpool import {own_name}"))
    }

    fn check_import_properties(&self, hostid: u64, args: &ImportPoolArgs<'_>) -> Result<(), Error> {
        let bad = |name: &str, why| Err(refused(name, PropertyRefusal::BadValue(why)));
        let text = |prop: PoolProp| match args.changes.get(prop.name()) {
            Some(NewValue::Text(text)) => Some(text.as_str()),
            _ => None,
        };
        if let Some(names) = text(PoolProp::Compatibility) {
            compatible_features(names).map_err(|reason| refused(PoolProp::Compatibility.name(), reason))?;
        }
        if let Some(path) = text(PoolProp::Cachefile) {
            cachefile_rule(path).map_err(|reason| refused(PoolProp::Cachefile.name(), reason))?;
        }
        if args.changes.get(PoolProp::Multihost.name()).is_some() && hostid == 0 {
            return bad(
                PoolProp::Multihost.name(),
                "needs a host id, which this system does not have",
            );
        }
        if args.is_on(PoolProp::Readonly) {
            let kept = [PoolProp::Altroot, PoolProp::Cachefile, PoolProp::Readonly].map(PoolProp::name);
            if let Some(name) = args.changes.names().find(|name| !kept.contains(name)) {
                return bad(name, "cannot be set in a pool that is imported read-only");
            }
        }
        let features: Vec<&str> = args
            .changes
            .names()
            .filter_map(|name| name.strip_prefix("feature@"))
            .collect();
        if features.is_empty() {
            return Ok(());
        }
        let versioned = args.changes.get(PoolProp::Version.name()).is_some();
        let known = self.device().supported_pool_features().ok();
        for feature in features {
            let property = format!("feature@{feature}");
            if versioned {
                return bad(&property, "cannot be enabled in a pool given a version");
            }
            if let Some(known) = &known
                && !known.iter().any(|known| known.name == feature)
            {
                return Err(refused(&property, PropertyRefusal::Unknown));
            }
        }
        Ok(())
    }

    /// Exports a pool (`ZFS_IOC_POOL_EXPORT`), as `zpool export` does. With [`ExportPoolArgs::unmount`] each mount of
    /// its resources is unmounted first, and without it a mount refuses the call, as for [`Zfs::destroy_pool`]. Then
    /// the kernel writes to the pool's devices that it is not in use, which lets any host import it, and unloads its
    /// keys. It logs `zpool export`, or `zpool export -f` with [`ExportPoolArgs::force`], to the pool's history before
    /// the pool goes, as truenas_pylibzfs logs it.
    ///
    /// # Errors
    ///
    /// [`Error::PoolRefused`] for a name no pool can have, and with [`PoolRefusal::Mounted`] when a resource of the
    /// pool is mounted unless [`ExportPoolArgs::unmount`]. [`Error::Unmount`] for a mount that could not be unmounted,
    /// with those before it unmounted, and the pool not exported. [`Error::NoSuchPool`] when no imported pool has the
    /// name, and [`Error::Ioctl`] with `EBUSY` while one of its resources is open, such as a volume, or mounted in
    /// another mount namespace, `EXDEV` for a pool that uses a hot spare it shares with another without
    /// [`ExportPoolArgs::force`], `EAGAIN` while the pool is suspended, `ZFS_ERR_EXPORT_IN_PROGRESS` while another call
    /// exports it, and `EPERM` without the privilege.
    pub fn export_pool(&self, args: &ExportPoolArgs<'_>) -> Result<(), Error> {
        let name = args.name;
        self.release_pool(name, args.unmount)?;
        let line = if args.force { "zpool export -f" } else { "zpool export" };
        let history = self.history_prefix().map(|prefix| log::line(prefix, line));
        let exported = self.device().pool_export(&PoolExportArgs {
            pool: name,
            force: args.force,
            hardforce: false,
            history: history.as_deref(),
        });
        match exported {
            Err(e) if e.errno() == Some(Errno::ENOENT) => Err(Error::NoSuchPool(name.to_owned())),
            done => Ok(done?),
        }
    }
}

#[cfg(test)]
mod tests;
