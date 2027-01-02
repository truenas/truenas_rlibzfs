// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Finding, importing and exporting pools.

use std::ffi::{c_char, c_int, c_void};
use std::mem::MaybeUninit;
use std::path::Path;
use std::sync::Arc;

use truenas_rlibzfs::{
    Error, ExportPoolArgs, ImportName, ImportPoolArgs, ImportSource, ImportablePool, ImportablePoolsArgs, PoolId,
    VdevNameArgs,
};

use super::{Named, rlibzfs_pool_config, rlibzfs_pool_status_info};
use crate::block::Arena;
use crate::call::{Fail, close, opened, pointer, status};
use crate::give::Give;
use crate::handle::{library, rlibzfs};
use crate::listing::{Listing, listing};
use crate::props::rlibzfs_new_prop;
use crate::take::{self, arg, required, take};
use crate::vdev::{rlibzfs_health, rlibzfs_vdev_name_args};

/// A pool that is not imported.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_importable_pool {
    /// The name.
    pub name: *const c_char,
    /// The GUID.
    pub guid: u64,
    /// The configuration that the kernel made out when it tried to load the pool, with the state of each vdev. The host
    /// is the one that last had the pool imported.
    pub config: rlibzfs_pool_config,
    /// The health that the pool would have once it is imported.
    pub health: rlibzfs_health,
    /// The status, with what `zpool import` says about it and about whether the pool can be imported.
    pub status: rlibzfs_pool_status_info,
    /// The library's own form of the pool, which `rlibzfs_import_pool()` uses.
    pub object: *const c_void,
}

impl Give for Named<Arc<ImportablePool>> {
    type C = rlibzfs_importable_pool;

    fn give(&self, arena: &mut Arena) -> rlibzfs_importable_pool {
        let Self(pool, names) = self;
        arena.keep(Arc::clone(pool));
        rlibzfs_importable_pool {
            name: pool.name().give(arena),
            guid: pool.guid(),
            config: Named(pool.config(), *names).give(arena),
            health: pool.health().give(arena),
            status: (pool.status(), pool.status_explanation()).give(arena),
            object: Arc::as_ptr(pool).cast(),
        }
    }
}

type Items = Box<dyn Iterator<Item = Result<Named<Arc<ImportablePool>>, Error>>>;

/// A listing of the pools that a search found.
#[derive(Debug)]
pub struct rlibzfs_importable_pools {
    list: Listing<Items, Named<Arc<ImportablePool>>>,
}

/// What `rlibzfs_importable_pools()` looks for.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_importable_pools_args {
    /// The devices and files to look at, and the directories to look at each device and file of, as with
    /// `zpool import -d`. NULL is for the block devices in the directories that `zpool import -s` searches. A path that
    /// does not exist is passed over.
    pub paths: *const *const c_char,
    /// How many there are.
    pub num_paths: usize,
    /// A cache file to find the pools in instead, such as `/etc/zfs/zpool.cache`, or NULL.
    pub cache_file: *const c_char,
    /// The name of the pool to look for, which several pools can share, or NULL for each pool.
    pub pool_name: *const c_char,
    /// The GUID of the pool to look for, or 0.
    pub pool_guid: u64,
    /// Finds destroyed pools too. The `state` in the configuration of one is `RLIBZFS_POOL_STATE_DESTROYED`.
    pub destroyed: MaybeUninit<bool>,
    /// How to name the vdevs.
    pub vdev_names: rlibzfs_vdev_name_args,
}

unsafe fn search<T>(
    args: *const rlibzfs_importable_pools_args,
    call: impl FnOnce(&ImportablePoolsArgs<'_>, VdevNameArgs) -> Result<T, Fail>,
) -> Result<T, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_importable_pools_args {
            paths,
            num_paths,
            cache_file,
            pool_name,
            pool_guid,
            destroyed,
            vdev_names,
        } = take::args(args);
        let given: Vec<&Path> = arg!(paths, num_paths);
        let source = match (paths.is_null(), arg!(cache_file)) {
            (false, Some(_)) => return Err(Fail::argument("is given as well as paths").at("cache_file")),
            (false, None) => ImportSource::Paths(&given),
            (true, Some(file)) => ImportSource::CacheFile(file),
            (true, None) => ImportSource::DefaultDirectories,
        };
        let pool = match (arg!(pool_name), arg!(pool_guid)) {
            (Some(_), Some(_)) => return Err(Fail::argument("is given as well as a name").at("pool_guid")),
            (Some(name), None) => Some(PoolId::Name(name)),
            (None, guid) => guid.map(PoolId::Guid),
        };
        let destroyed = arg!(destroyed);
        let args = ImportablePoolsArgs {
            source,
            pool,
            destroyed,
        };
        call(&args, arg!(vdev_names))
    }
}

/// Looks for the pools that could be imported, as `zpool import` does, and lists them. Reading a pool has the kernel
/// try to load it, which writes nothing but can take seconds. After an item that failed the listing goes on with the
/// next pool. It needs root.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_importable_pools(
    zfs: *const rlibzfs,
    args: *const rlibzfs_importable_pools_args,
) -> *mut rlibzfs_importable_pools {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let list = search(args, |args, names| {
            Listing::open(zfs, |zfs| {
                let pools = zfs.importable_pools(args)?;
                Ok(Box::new(pools.map(move |pool| Ok(Named(Arc::new(pool?), names)))) as Items)
            })
        })?;
        Ok(rlibzfs_importable_pools { list })
    })
}

/// The next pool, which lasts until the next read or the close.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_importable_pools_read(
    list: *mut rlibzfs_importable_pools,
) -> *const rlibzfs_importable_pool {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { listing(list)?.list.read() })
}

/// Ends a listing. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_importable_pools_close(list: *mut rlibzfs_importable_pools) {
    // SAFETY: the caller keeps the header's rules.
    unsafe { close(list) };
}

/// What `rlibzfs_import_pool()` imports.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_import_pool_args {
    /// The pool, as `rlibzfs_importable_pools_read()` returned it, before the next read or the close. It has to be
    /// given.
    pub pool: *const rlibzfs_importable_pool,
    /// The name to give it, or NULL for the one that it has.
    pub new_name: *const c_char,
    /// Gives it `new_name` only until it is exported. Its devices and the cache file keep the name that it had.
    pub temporary: MaybeUninit<bool>,
    /// The pool properties to set. `altroot` and `readonly` last until the pool is exported.
    pub props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_props: usize,
    /// The names of features to enable, such as `zstd_compress`.
    pub features: *const *const c_char,
    /// How many there are.
    pub num_features: usize,
    /// Imports a pool that another host had imported and did not export. Two hosts that have a pool imported at the
    /// same time destroy it.
    pub force: MaybeUninit<bool>,
    /// Imports a pool whose log devices are missing, without the last seconds of synchronous writes that they can hold.
    pub allow_missing_log: MaybeUninit<bool>,
}

unsafe fn importing<'a>(args: *const rlibzfs_import_pool_args) -> Result<ImportPoolArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_import_pool_args {
            pool,
            new_name,
            temporary,
            props,
            num_props,
            features,
            num_features,
            force,
            allow_missing_log,
        } = take::args(args);
        let pool = pool
            .as_ref()
            .and_then(|pool| pool.object.cast::<ImportablePool>().as_ref());
        let mut args = ImportPoolArgs::new(required(pool).map_err(|fail| fail.at("pool"))?);
        args.name = match (arg!(new_name), arg!(temporary)) {
            (None, false) => ImportName::Unchanged,
            (None, true) => return Err(Fail::argument("is given without a new name").at("temporary")),
            (Some(name), false) => ImportName::New(name),
            (Some(name), true) => ImportName::Temporary(name),
        };
        args.force = arg!(force);
        args.allow_missing_log = arg!(allow_missing_log);
        for (name, value) in arg!(props, num_props) {
            args.set(name, value)?;
        }
        for feature in arg!(features, num_features) {
            args.enable_feature(feature)?;
        }
        Ok(args)
    }
}

/// Imports a pool, as `zpool import -N` does. It mounts nothing and loads no key.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_import_pool(zfs: *const rlibzfs, args: *const rlibzfs_import_pool_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.import_pool(&importing(args)?)?) })
}

/// What `rlibzfs_export_pool()` exports.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_export_pool_args {
    /// The pool. It has to be given.
    pub name: *const c_char,
    /// Unmounts everything in the pool first. Without it anything mounted fails the call with `RLIBZFS_E_POOL_MOUNTED`.
    pub unmount: MaybeUninit<bool>,
    /// Exports a pool that uses a hot spare it shares with another pool.
    pub force: MaybeUninit<bool>,
}

/// Exports a pool, as `zpool export` does, so that any host can import it, and unloads its keys. It fails with `EBUSY`
/// while a resource of the pool is open, such as a volume.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_export_pool(zfs: *const rlibzfs, args: *const rlibzfs_export_pool_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_export_pool_args => ExportPoolArgs { name, unmount, force });
        Ok(library(zfs)?.export_pool(&args)?)
    })
}

#[cfg(test)]
mod tests;
