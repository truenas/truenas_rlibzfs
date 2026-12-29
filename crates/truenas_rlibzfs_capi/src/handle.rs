// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! The handle, and what it tells of the module.

use std::ffi::{CString, c_char};
use std::mem::MaybeUninit;
use std::sync::Arc;

use truenas_rlibzfs::{ModuleVersion, OpenArgs, PoolFeature, PropertyInfo, Zfs};

use crate::block::{Arena, Owned};
use crate::call::{Fail, close, opened, pointer, result};
use crate::give::{Give, array, give};
use crate::tables::{rlibzfs_property_class, rlibzfs_property_type};
use crate::take::{self, arg, required};

/// The ZFS module, which `rlibzfs_open()` opens.
#[derive(Debug)]
pub struct rlibzfs {
    pub(crate) zfs: Arc<Zfs>,
    version: Owned<rlibzfs_module_version>,
    history_prefix: Option<CString>,
}

impl rlibzfs {
    pub(crate) fn new(zfs: Zfs) -> Self {
        Self {
            version: Owned::new(|arena| zfs.version().give(arena)),
            history_prefix: zfs.history_prefix().and_then(|prefix| CString::new(prefix).ok()),
            zfs: Arc::new(zfs),
        }
    }
}

/// The handle that C passes.
///
/// # Safety
///
/// `zfs` is NULL or a handle that is not closed for as long as the reference is used.
pub(crate) unsafe fn handle<'a>(zfs: *const rlibzfs) -> Result<&'a rlibzfs, Fail> {
    // SAFETY: as the caller says.
    required(unsafe { zfs.as_ref() }).map_err(|fail| fail.at("zfs"))
}

/// The library behind the handle that C passes.
///
/// # Safety
///
/// As for [`handle`].
pub(crate) unsafe fn library<'a>(zfs: *const rlibzfs) -> Result<&'a Zfs, Fail> {
    // SAFETY: as the caller says.
    Ok(&unsafe { handle(zfs) }?.zfs)
}

/// How `rlibzfs_open()` sets up the handle.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_open_args {
    /// What goes in front of each line that a change logs to a pool's history, or NULL for `truenas-rlibzfs: `.
    pub history_prefix: *const c_char,
    /// Logs nothing to a pool's history.
    pub no_history: MaybeUninit<bool>,
}

/// Opens the ZFS module. It fails with `ENOTSUP` for a ZFS release other than 2.4, or a kernel before Linux 6.18.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_open(args: *const rlibzfs_open_args) -> *mut rlibzfs {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let rlibzfs_open_args {
            history_prefix,
            no_history,
        } = take::args(args);
        let prefix: Option<&str> = arg!(history_prefix);
        let args = match arg!(no_history) {
            true => OpenArgs { history_prefix: None },
            false => prefix.map_or_else(OpenArgs::default, |prefix| OpenArgs {
                history_prefix: Some(prefix),
            }),
        };
        Ok(rlibzfs::new(Zfs::open_with(&args)?))
    })
}

/// Closes the module. Listings and other results stay as they are and can be used and freed later. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_close(zfs: *mut rlibzfs) {
    // SAFETY: the caller keeps the header's rules.
    unsafe { close(zfs) };
}

/// The release of the loaded ZFS module.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_module_version {
    /// The first number, such as 2 of `2.4.1-1`.
    pub major: u32,
    /// The second number.
    pub minor: u32,
    /// The third number.
    pub patch: u32,
    /// What follows the `-`, such as `1` or `rc2`.
    pub release: *const c_char,
}

give!(ModuleVersion => rlibzfs_module_version { major, minor, patch, release });

/// The release of the loaded ZFS module, which belongs to the handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_version(zfs: *const rlibzfs) -> *const rlibzfs_module_version {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { Ok(Some(handle(zfs)?.version.as_ptr().cast_mut())) })
}

/// What goes in front of the lines that changes log, which belongs to the handle, or NULL when they log none.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_history_prefix(zfs: *const rlibzfs) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe {
        let prefix = handle(zfs)?.history_prefix.as_ref();
        Ok(prefix.map(|prefix| prefix.as_ptr().cast_mut()))
    })
}

/// A pool feature that the loaded module supports.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_pool_feature {
    /// The GUID that pools record, such as `com.delphix:async_destroy`.
    pub guid: *const c_char,
    /// The name, which pool properties have after `feature@`.
    pub name: *const c_char,
    /// What the feature does.
    pub description: *const c_char,
    /// Whether a module without the feature can import a pool in which it is active, read-only.
    pub readonly_compatible: bool,
    /// Whether the feature is needed to read the pool's meta object set.
    pub required_for_mos: bool,
    /// Whether enabling the feature activates it.
    pub activate_on_enable: bool,
    /// Whether the resources that use the feature are what activate it.
    pub per_dataset: bool,
}

give!(PoolFeature => rlibzfs_pool_feature {
    guid, name, description, readonly_compatible, required_for_mos, activate_on_enable, per_dataset,
});

/// Pool features.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_pool_features {
    /// The features.
    pub items: *const rlibzfs_pool_feature,
    /// How many there are.
    pub count: usize,
}

impl Give for Vec<PoolFeature> {
    type C = rlibzfs_pool_features;

    fn give(&self, arena: &mut Arena) -> rlibzfs_pool_features {
        let (items, count) = array(self, arena);
        rlibzfs_pool_features { items, count }
    }
}

/// The pool features that the loaded module supports.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_supported_pool_features(zfs: *const rlibzfs) -> *mut rlibzfs_pool_features {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe { Ok(library(zfs)?.supported_pool_features()?) })
}

/// What the loaded module says of a property.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_property_info {
    /// The name.
    pub name: *const c_char,
    /// How the value is typed.
    pub prop_type: rlibzfs_property_type,
    /// The default value as text, which is empty when there is none.
    pub default_value: *const c_char,
    /// The values that the property takes, as `zfs get` describes them, such as `on | off`.
    pub values: *const c_char,
    /// Whether the property cannot be set.
    pub readonly: bool,
    /// Whether the property can be set only at creation.
    pub setonce: bool,
    /// Whether a listing of every property shows it.
    pub visible: bool,
    /// The types of resource that have the property, such as `filesystem`. A pool's or vdev's names none.
    pub datasets: *const *const c_char,
    /// How many there are.
    pub num_datasets: usize,
}

impl Give for PropertyInfo {
    type C = rlibzfs_property_info;

    fn give(&self, arena: &mut Arena) -> rlibzfs_property_info {
        let Self {
            name,
            prop_type,
            default,
            values,
            readonly,
            setonce,
            visible,
            datasets,
        } = self;
        let (datasets, num_datasets) = array(datasets, arena);
        rlibzfs_property_info {
            name: name.give(arena),
            prop_type: prop_type.give(arena),
            default_value: default.give(arena),
            values: values.give(arena),
            readonly: *readonly,
            setonce: *setonce,
            visible: *visible,
            datasets,
            num_datasets,
        }
    }
}

/// What the loaded module says of its properties.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_property_infos {
    /// The properties.
    pub items: *const rlibzfs_property_info,
    /// How many there are.
    pub count: usize,
}

impl Give for Vec<PropertyInfo> {
    type C = rlibzfs_property_infos;

    fn give(&self, arena: &mut Arena) -> rlibzfs_property_infos {
        let (items, count) = array(self, arena);
        rlibzfs_property_infos { items, count }
    }
}

/// The properties of a class that the loaded module supports.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_supported_properties(
    zfs: *const rlibzfs,
    of: MaybeUninit<rlibzfs_property_class>,
) -> *mut rlibzfs_property_infos {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe { Ok(library(zfs)?.supported_properties(arg!(of))?) })
}

#[cfg(test)]
mod tests;
