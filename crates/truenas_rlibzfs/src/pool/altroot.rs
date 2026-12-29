// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::sync::{MutexGuard, PoisonError};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{Ioc, PoolGetPropsArgs};

use crate::error::Error;
use crate::props::value_source;
use crate::zfs::Zfs;

/// Where a read takes a pool's alternate root from, which the `mountpoint` of each of its filesystems starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Altroot<'a> {
    /// From the cache of the [`Zfs`] handle. Each use costs one ioctl that checks the cache against the generation
    /// of the kernel's pool namespace (`ZFS_IOC_POOL_CONFIGS` with no output buffer), and empties the cache when the
    /// generation moved. Only creating and importing a pool set its alternate root. The generation moves when a pool
    /// is created, destroyed, imported writable or exported (`spa_write_cachefile`, `module/zfs/spa_config.c`), but
    /// not when one is imported read-only (`spa_import`, `module/zfs/spa.c`) or exported with `zpool export -F`
    /// (`spa_export_common`). [`Zfs::import_pool`] drops the pool it imports from the cache of its own handle. A pool
    /// that something else exported that way and imported read-only under the same name is read with the alternate root
    /// it had before, until the generation next moves. [`Altroot::Fresh`] reads it afresh.
    #[default]
    Cached,
    /// From the kernel, read again for this call and left out of the cache (`ZFS_IOC_POOL_GET_PROPS`).
    Fresh,
    /// The caller's own value, `None` for a pool without one, with no ioctl.
    Known(Option<&'a str>),
}

#[derive(Debug, Default)]
pub(crate) struct Altroots {
    generation: u64,
    /// How many pools the handle imported, each of which may have another alternate root than before.
    imports: u64,
    roots: HashMap<String, Option<String>>,
}

impl Zfs {
    pub(crate) fn altroot(&self, pool: &str, from: Altroot<'_>) -> Result<Option<String>, Error> {
        match from {
            Altroot::Known(root) => Ok(root.map(str::to_owned)),
            Altroot::Fresh => self.pool_altroot(pool),
            Altroot::Cached => {
                let known = self.altroots().generation;
                let now = self.device().pool_generation(known)?.unwrap_or(known);
                let state = {
                    let mut cache = self.altroots();
                    if cache.generation < now {
                        cache.generation = now;
                        cache.roots.clear();
                    }
                    if let Some(root) = cache.roots.get(pool) {
                        return Ok(root.clone());
                    }
                    (cache.generation, cache.imports)
                };
                let root = self.pool_altroot(pool)?;
                let mut cache = self.altroots();
                if (cache.generation, cache.imports) == state {
                    cache.roots.insert(pool.to_owned(), root.clone());
                }
                Ok(root)
            }
        }
    }

    /// Drops what the cache holds of a pool that the handle imported, since a read-only import leaves the generation as
    /// it was.
    pub(super) fn forget_altroot(&self, pool: &str) {
        let mut cache = self.altroots();
        cache.imports += 1;
        cache.roots.remove(pool);
    }

    /// The cache, locked only around what reads and changes it, never across an ioctl, so that one thread's slow
    /// ioctl holds up no other thread's lookup.
    fn altroots(&self) -> MutexGuard<'_, Altroots> {
        self.altroots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pool_altroot(&self, pool: &str) -> Result<Option<String>, Error> {
        altroot_in(&self.device().pool_get_props(&PoolGetPropsArgs { pool, opt_in: &[] })?)
    }
}

pub(crate) fn altroot_in(props: &NvList) -> Result<Option<String>, Error> {
    let ioc = Ioc::PoolGetProps;
    let Some(NvValue::Nvlist(altroot)) = props.get("altroot") else {
        return Ok(None);
    };
    match value_source(altroot).0 {
        Some(NvValue::String(root)) => Ok(Some(
            root.to_str()
                .map_err(|_| Error::BadReply {
                    ioc,
                    what: "an altroot that is not UTF-8",
                })?
                .to_owned(),
        )),
        _ => Err(Error::BadReply {
            ioc,
            what: "an altroot that is not a string",
        }),
    }
}

#[cfg(test)]
mod tests;
