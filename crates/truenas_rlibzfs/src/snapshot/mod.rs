// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod bookmark;
pub(crate) mod create;
pub(crate) mod destroy;
pub(crate) mod holds;
#[cfg(any(test, feature = "__fuzz"))]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod model;
pub(crate) mod rename;
pub(crate) mod rollback;
pub(crate) mod select;

use std::collections::BTreeMap;

use truenas_nvpair::NvValue;
use truenas_zfs_ioctl::{Ioc, SnapshotListArgs, Space};

use crate::error::Error;
use crate::pool::altroot::Altroot;
use crate::props::ZfsPropSet;
use crate::resource::list::{Resources, Shared};
use crate::resource::{ResourceMask, Want};
use crate::zfs::Zfs;

/// What [`Zfs::snapshots`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotsArgs<'a> {
    /// The filesystem or volume whose snapshots are listed.
    pub resource: &'a str,
    /// The properties wanted of each snapshot, as for [`ResourceArgs::props`](crate::ResourceArgs::props).
    pub props: ZfsPropSet,
    /// The other parts wanted of each snapshot.
    pub want: ResourceMask,
    /// The first transaction group whose snapshots are listed, or none for no lower bound.
    pub min_txg: Option<u64>,
    /// The last transaction group whose snapshots are listed, or none for no upper bound.
    pub max_txg: Option<u64>,
    /// The order the snapshots come in. Any order but the kernel's reads and holds the whole list before the first
    /// snapshot comes.
    pub order: SnapshotOrder,
}

/// The order [`Zfs::snapshots`] gives snapshots in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SnapshotOrder {
    /// The kernel's order, which follows how it stores the names and not when the snapshots were made. Each snapshot
    /// comes as soon as it is read.
    #[default]
    Unsorted,
    /// Oldest first, by the transaction group each snapshot was created in, as `zfs_iter_snapshots_sorted` orders
    /// them (`lib/libzfs/libzfs_iter.c`).
    CreateTxg,
}

impl Zfs {
    /// Lists the snapshots of a resource that were created from [`SnapshotsArgs::min_txg`] to
    /// [`SnapshotsArgs::max_txg`] (`ZFS_IOC_SNAPSHOT_LIST_NEXT`), in [`SnapshotsArgs::order`].
    ///
    /// For [`SnapshotOrder::CreateTxg`] the whole list is read before this returns, and an error while reading it is
    /// then the only item, so that no part of the list comes in an order that later snapshots would break. A snapshot
    /// renamed while the list is read can be read under its old name and its new one, and only the name read last is
    /// kept, as `zfs_sort_snaps` keeps it (`lib/libzfs/libzfs_iter.c`).
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::snapshot_list`](truenas_zfs_ioctl::ZfsDevice::snapshot_list) here. The kernel's errors
    /// arrive through the iterator, which ends with [`Error::Ioctl`] with `ENOENT` for a resource that does not
    /// exist, read with one more `ZFS_IOC_OBJSET_STATS` once it lists nothing.
    pub fn snapshots(&self, args: &SnapshotsArgs<'_>) -> Result<Resources<'_>, Error> {
        let want = Want {
            props: args.props,
            mask: args.want,
        };
        let list = self.device().snapshot_list(&SnapshotListArgs {
            dataset: args.resource,
            want: want.raw(),
            min_txg: args.min_txg,
            max_txg: args.max_txg,
        })?;
        let snapshots = Resources::new(list, want, Shared::new(self, Altroot::Cached), args.resource);
        Ok(match args.order {
            SnapshotOrder::Unsorted => snapshots,
            SnapshotOrder::CreateTxg => snapshots.by_create_txg(),
        })
    }

    /// The user holds on a snapshot: each hold's tag, with when it was placed in seconds since the epoch
    /// (`ZFS_IOC_GET_HOLDS`).
    ///
    /// # Errors
    ///
    /// [`Error::Ioctl`] with `ENOENT` when no resource has the name, and [`Error::BadReply`] for a tag that is not
    /// UTF-8. A filesystem or volume has no holds, so it gets an empty map (`dsl_dataset_get_holds`,
    /// `module/zfs/dsl_userhold.c`).
    pub fn snapshot_holds(&self, snapshot: &str) -> Result<BTreeMap<String, u64>, Error> {
        let ioc = Ioc::GetHolds;
        let list = self.device().snapshot_holds(snapshot)?;
        let mut out = BTreeMap::new();
        for pair in &list {
            let (Some(tag), NvValue::Uint64(time)) = (pair.name_str(), pair.value()) else {
                return Err(Error::BadReply {
                    ioc,
                    what: "a hold that is not a UTF-8 tag and a time",
                });
            };
            out.insert(tag.to_owned(), *time);
        }
        Ok(out)
    }

    /// The space written to a filesystem, volume or snapshot since an older snapshot or a bookmark of it, as
    /// [`ZfsDevice::space_written_since`](truenas_zfs_ioctl::ZfsDevice::space_written_since) reads it.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::space_written_since`](truenas_zfs_ioctl::ZfsDevice::space_written_since).
    pub fn space_written_since(&self, resource: &str, since: &str) -> Result<Space, Error> {
        Ok(self.device().space_written_since(resource, since)?)
    }

    /// The space that destroying the snapshots from `first` to `last` of one resource would free, as
    /// [`ZfsDevice::space_freed_by_destroying`](truenas_zfs_ioctl::ZfsDevice::space_freed_by_destroying) reads it.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::space_freed_by_destroying`](truenas_zfs_ioctl::ZfsDevice::space_freed_by_destroying).
    pub fn space_freed_by_destroying(&self, first: &str, last: &str) -> Result<Space, Error> {
        Ok(self.device().space_freed_by_destroying(first, last)?)
    }
}
