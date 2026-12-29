// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ops::RangeInclusive;
use std::path::Path;

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::PoolSetPropsArgs;

use super::status::{Compat, DATA_COMPAT_D, SYSCONF_COMPAT_D, load_compat, open_dir};
use crate::error::Error;
use crate::props::set::{Changes, ZFS_MAXPROPLEN, encode, is_user_name, refused, text_value};
use crate::props::{NewValue, PoolProp, PropertyRefusal, ZfsTypes};
use crate::resource::name::name_error;
use crate::zfs::Zfs;

/// The `ashift` a vdev can have besides 0 (`ASHIFT_MIN` and `ASHIFT_MAX`, `include/sys/spa.h`).
const ASHIFTS: RangeInclusive<u64> = 9..=16;

/// What [`Zfs::set_pool_properties`] sets: the properties that [`SetPoolPropertiesArgs::set`] took and the features
/// that [`SetPoolPropertiesArgs::enable_feature`] took, on an imported pool.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetPoolPropertiesArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    changes: Changes,
}

impl<'a> SetPoolPropertiesArgs<'a> {
    /// Nothing to set yet on `pool`.
    pub fn new(pool: &'a str) -> Self {
        Self {
            pool,
            changes: Changes::default(),
        }
    }

    /// Adds a property to set, by the name of a [`PoolProp`] or of a user property, replacing what was given for it
    /// before. A size is a number of bytes, and an index property takes the name of a value.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for a property that is read-only, set only at creation or at import, a value of
    /// the wrong kind, a name that no value of an index property has, text longer than libzfs takes, an `ashift`
    /// other than 0 or 9 to 16, and a `bootfs` that is not empty or a filesystem or snapshot of the pool, as
    /// `zpool_valid_proplist` refuses them (`lib/libzfs/libzfs_pool.c`). The kernel stores such values without a
    /// check, and stops the system on some of them.
    pub fn set(&mut self, property: impl AsRef<str>, value: impl Into<NewValue>) -> Result<&mut Self, Error> {
        let name = property.as_ref();
        let value = match PoolProp::from_name(name) {
            Some(PoolProp::Altroot | PoolProp::Readonly) => Err(PropertyRefusal::ImportOnly),
            Some(prop) => encode(prop, value.into()).and_then(|value| pool_rule(self.pool, prop, value)),
            None if is_user_name(name) => text_value(value, Some(ZFS_MAXPROPLEN)),
            None => Err(PropertyRefusal::Unknown),
        }
        .map_err(|reason| refused(name, reason))?;
        self.changes.put(name, value);
        Ok(self)
    }

    /// Adds a feature to enable, by its short name such as `zstd_compress`. The kernel refuses one it does not have.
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
}

impl Zfs {
    /// Sets the properties and enables the features in `args` on an imported pool (`ZFS_IOC_POOL_SET_PROPS`). The
    /// kernel checks them all before it sets any, and then sets them all at once. It applies `cachefile` only when
    /// it is the only property sent, and drops it from a longer list (`zfs_ioc_pool_set_props`,
    /// `module/zfs/zfs_ioctl.c`), so a `cachefile` given with other properties is sent on its own once they are
    /// set. Then it logs `zpool set (properties) <pool>` to the pool's history, or `zpool set (user properties)
    /// <pool>` when each property set is a user property, in the words of truenas_pylibzfs's two calls.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for a `compatibility` that names a file that cannot be read, no file at all, or a
    /// file of `/etc/zfs/compatibility.d` with a feature the crate does not know, and for a `cachefile` in a
    /// directory that does not exist, which it reads before anything is set, as `zpool_valid_proplist` does. The
    /// kernel would take either, and then fail to apply the one or to write the other. [`Error::Ioctl`] with
    /// `EINVAL` for a value the kernel refuses, such as an unknown feature or a `comment` that is not printable,
    /// `E2BIG` for a `comment` longer than 32 bytes, `EPERM` without the privilege to configure pools, and `EROFS`
    /// for a pool imported read-only. [`Error::HistoryNotLogged`] when the properties were set but the history line
    /// could not be logged.
    pub fn set_pool_properties(&self, args: &SetPoolPropertiesArgs<'_>) -> Result<(), Error> {
        let check = |prop: PoolProp, rule: fn(&str) -> Result<(), PropertyRefusal>| match args.changes.get(prop.name())
        {
            Some(NewValue::Text(value)) => rule(value).map_err(|reason| refused(prop.name(), reason)),
            _ => Ok(()),
        };
        check(PoolProp::Compatibility, compatibility_rule)?;
        check(PoolProp::Cachefile, cachefile_rule)?;
        let (mut cachefile, mut others) = (NvList::new(), NvList::new());
        for pair in args.changes.to_nvlist()? {
            match pair.name_str() == Some(PoolProp::Cachefile.name()) {
                true => cachefile.extend([pair]),
                false => others.extend([pair]),
            }
        }
        let others = (cachefile.is_empty() || !others.is_empty()).then_some(&others);
        for props in others.into_iter().chain((!cachefile.is_empty()).then_some(&cachefile)) {
            self.device()
                .pool_set_props(&PoolSetPropsArgs { pool: args.pool, props })?;
        }
        self.log(|| {
            let user = !args.changes.is_empty() && args.changes.names().all(is_user_name);
            let what = if user { "user properties" } else { "properties" };
            format!("zpool set ({what}) {}", args.pool)
        })
    }
}

/// The rules of a pool property's value that `zpool_valid_proplist` checks and the kernel does not
/// (`spa_prop_validate`, `module/zfs/spa.c`).
pub(crate) fn pool_rule(pool: &str, prop: PoolProp, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    match (prop, &value) {
        (PoolProp::Ashift, NewValue::Number(ashift)) if *ashift != 0 && !ASHIFTS.contains(ashift) => {
            Err(PropertyRefusal::BadValue("must be 0 or from 9 to 16"))
        }
        (PoolProp::Bootfs, NewValue::Text(bootfs)) if !bootfs_valid(pool, bootfs) => Err(PropertyRefusal::BadValue(
            "must be empty or a filesystem or snapshot of the pool",
        )),
        (PoolProp::Comment, NewValue::Text(comment)) if !comment.bytes().all(|b| (b' '..=b'~').contains(&b)) => {
            Err(PropertyRefusal::BadValue("must hold only printable ASCII characters"))
        }
        _ => Ok(value),
    }
}

fn bootfs_valid(pool: &str, bootfs: &str) -> bool {
    bootfs.is_empty()
        || (name_error(bootfs, ZfsTypes::FILESYSTEM | ZfsTypes::SNAPSHOT, false).is_none()
            && bootfs
                .strip_prefix(pool)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
}

fn compatibility_rule(names: &str) -> Result<(), PropertyRefusal> {
    compatible_features(names).map(drop)
}

/// The features a `compatibility` of `names` allows, each by its index in [`features`](fn@crate::features).
pub(crate) fn compatible_features(names: &str) -> Result<Vec<bool>, PropertyRefusal> {
    compatibility_verdict(load_compat(
        names,
        Path::new(SYSCONF_COMPAT_D),
        Path::new(DATA_COMPAT_D),
    ))
}

/// `zpool_load_compat`'s verdict, which takes an unknown feature in a file of `/usr/share/zfs/compatibility.d`, since
/// a newer ZFS may have shipped it.
fn compatibility_verdict(compat: Compat) -> Result<Vec<bool>, PropertyRefusal> {
    match compat {
        Compat::Ok(allowed) | Compat::WarnToken(allowed) => Ok(allowed),
        Compat::BadFile => Err(PropertyRefusal::BadValue(
            "names a compatibility file that cannot be read or parsed",
        )),
        Compat::NoFiles => Err(PropertyRefusal::BadValue("names no compatibility file")),
        Compat::BadToken => Err(PropertyRefusal::BadValue(
            "names a file of /etc/zfs/compatibility.d with an unknown feature",
        )),
    }
}

pub(crate) fn cachefile_rule(path: &str) -> Result<(), PropertyRefusal> {
    if path.is_empty() || path == "none" {
        return Ok(());
    }
    let Some((dir, file)) = path.rsplit_once('/').filter(|_| path.starts_with('/')) else {
        return Err(PropertyRefusal::BadValue("must be empty, none or an absolute path"));
    };
    if file.is_empty() || file == "." || file == ".." {
        return Err(PropertyRefusal::BadValue("must name a file"));
    }
    if !dir.is_empty() && open_dir(Path::new(dir)).is_none() {
        return Err(PropertyRefusal::BadValue("must be in a directory that exists"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
