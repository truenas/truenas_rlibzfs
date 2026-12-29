// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! ZFS pools and resources in the form `zpool` and `zfs` show them, read through the `/dev/zfs` ioctls without
//! libzfs.
//!
//! [`Zfs`] wraps a [`ZfsDevice`](truenas_zfs_ioctl::ZfsDevice), which sends the ioctls, and builds on what they
//! return: properties with their defaults and sources, pool health and status, the vdev tree, and the parts that
//! come from the mount table. A read takes the set of properties it wants, a [`ZfsPropSet`] or a
//! [`PoolPropSet`], and a mask of the other parts it wants, as `statx` does, and the answer says which parts it got.
//! A call that takes options takes one argument struct, whose fields default to the common case.
//!
//! It changes them too, as `zfs` and `zpool` do, and logs each change to the pool's history as truenas_pylibzfs does.
//! It finds the pools that could be imported, and imports and exports them. It sends and receives replication streams
//! as `zfs send` and `zfs receive` do ([`Zfs::send`], [`Zfs::receive`], [`Zfs::resume_send`]), and replicates a
//! snapshot from one place on the host to another in one call ([`Zfs::local_replicate`]).
//!
//! Ask for the narrowest set that holds what the caller reads. Any resource property beyond the fixed statistics
//! costs the kernel a walk of every property of each resource, and [`ZfsPropSet::ALL`] adds an ioctl, the mount
//! table and the pool's alternate root on top, so it suits a tool that prints everything rather than a program that
//! reads a few values. [`ZfsPropSet`] lists what each property costs.
//!
//! ```no_run
//! use truenas_rlibzfs::{ZfsProp, ZfsPropSet, WalkResourcesArgs, Zfs};
//!
//! let zfs = Zfs::open()?;
//! let args = WalkResourcesArgs {
//!     root: "tank",
//!     props: ZfsPropSet::of(&[ZfsProp::Used, ZfsProp::Mountpoint]),
//!     ..Default::default()
//! };
//! for resource in zfs.walk_resources(&args)? {
//!     let resource = resource?;
//!     let used = resource.props().number(ZfsProp::Used);
//!     let mountpoint = resource.props().string(ZfsProp::Mountpoint);
//!     println!("{} {used:?} {mountpoint:?}", resource.name());
//! }
//! # Ok::<(), truenas_rlibzfs::Error>(())
//! ```
//!
//! # Importing a pool
//!
//! [`Zfs::importable_pools`] finds pools by the labels of their devices, or in a cache file, and tells what
//! `zpool import` prints of each. [`Zfs::import_pool`] imports one that it found.
//!
//! ```no_run
//! use truenas_rlibzfs::{ImportPoolArgs, ImportablePoolsArgs, PoolId, Zfs};
//!
//! let zfs = Zfs::open()?;
//! let args = ImportablePoolsArgs {
//!     pool: Some(PoolId::Name("tank")),
//!     ..Default::default()
//! };
//! for pool in zfs.importable_pools(&args)? {
//!     let pool = pool?;
//!     println!("{} is {}: {:?}", pool.name(), pool.health(), pool.status_explanation());
//!     zfs.import_pool(ImportPoolArgs::new(&pool).set("altroot", "/mnt")?)?;
//! }
//! # Ok::<(), truenas_rlibzfs::Error>(())
//! ```
//!
//! # Naming a vdev
//!
//! A call that takes a vdev of a pool names it as `zpool` does (`zpool_find_vdev`, `lib/libzfs/libzfs_pool.c`). A
//! GUID names any vdev, in decimal or in hexadecimal after `0x`. An interior vdev also has the name `zpool status`
//! gives it, such as `mirror-0` or `raidz2-1`. A device also has its path, absolute or relative to the directories
//! `zpool import` searches by default, such as `sda` for `/dev/sda`. The path of a whole disk leaves its partition
//! off. `ZPOOL_IMPORT_PATH` is not read.

mod error;
mod events;
mod features;
mod pool;
mod props;
mod replication;
mod resource;
mod snapshot;
mod zfs;

/// Entry points for the targets in `fuzz/`, which are not part of the API.
#[cfg(feature = "__fuzz")]
#[doc(hidden)]
pub mod fuzz {
    pub use crate::pool::errlog::fuzz as errlog;
    pub use crate::pool::history::fuzz as history;
    pub use crate::pool::search::fuzz as search;
    pub use crate::replication::fuzz as replication;
    pub use crate::replication::inflate::fuzz as inflate;
}

pub use error::Error;
pub use events::{Event, Events};
pub use features::{FeatureDesc, FeatureFlags, features};
pub use pool::altroot::Altroot;
pub use pool::create::{CreatePoolArgs, DestroyPoolArgs};
pub use pool::errlog::ErrorEntry;
pub use pool::explain::StatusExplanation;
pub use pool::history::{History, HistoryRecord, PoolHistoryArgs};
pub use pool::import::{ExportPoolArgs, ImportError, ImportName, ImportPoolArgs};
pub use pool::iostat::{IoClassStats, VdevIoStats};
pub use pool::label::{VdevLabel, clear_vdev_label, read_vdev_label};
pub use pool::maintenance::{
    ClearPoolErrorsArgs, DedupPrune, OfflineDeviceArgs, OnlineDeviceArgs, PoolScan, PoolTrim, PoolUpgrade,
    PruneDedupTableArgs, ScanPoolArgs, TrimPoolArgs, UpgradePoolArgs, WaitActivity, WaitForActivityArgs,
};
pub use pool::naming::VdevNameArgs;
pub use pool::search::{ImportSource, ImportablePool, ImportablePools, ImportablePoolsArgs, PoolId};
pub use pool::set::SetPoolPropertiesArgs;
pub use pool::status::PoolStatus;
pub use pool::topology::{AddVdevsArgs, AttachVdevArgs, DeviceRefusal, ReplaceVdevArgs};
pub use pool::vdev_props::VdevPropertiesArgs;
pub use pool::vdevs::{Device, Parity, PoolRefusal, PoolVdevs, VdevClass, VdevRefusal, VdevSpec};
pub use pool::{
    ActionState, CheckpointState, CheckpointStats, FeatureState, Health, Pool, PoolArgs, PoolConfig, PoolMask,
    PoolState, Pools, PoolsArgs, RaidzExpandStats, RebuildState, RebuildStats, RemovalStats, ScanFunc, ScanState,
    ScanStats, Vdev, VdevAux, VdevState, VdevStats,
};
pub use props::{
    IndexValue, NewValue, PoolProp, PoolPropSet, PoolProps, Prop, PropAttr, PropDesc, Property, PropertyRefusal,
    PropertyType, Props, Source, Value, VdevProp, VdevProps, ZfsProp, ZfsPropSet, ZfsProps, ZfsTypes,
};
pub use replication::{
    LocalReplicateArgs, LocalStream, PropertyNotReceived, ReceiveArgs, ReceiveSummary, ReplicationCancel,
    ReplicationError, ResumeSendArgs, ResumeStream, ResumeToken, SendArgs, SendProgress, SendStatus, SendStream,
    StreamError, TokenError,
};
pub use resource::clone::CloneSnapshotArgs;
pub use resource::create::{CreateResourceArgs, NewResource};
pub use resource::destroy::{DestroyFailure, DestroyResourceArgs};
pub use resource::encryption::{
    ChangeEncryptionKeyArgs, EncryptionInfo, KeyFormat, KeyRefusal, KeySource, LoadEncryptionKeyArgs, NewEncryption,
    NewKeySource,
};
pub use resource::list::{
    ChildResourcesArgs, Resources, RootFilesystems, RootFilesystemsArgs, Walk, WalkResourcesArgs,
};
pub use resource::mount::{MountOptions, MountResourceArgs, MountXattr, UnmountResourceArgs};
pub use resource::rename::RenameResourceArgs;
pub use resource::set::{InheritResourcePropertyArgs, InheritSource, SetResourcePropertiesArgs};
pub use resource::userspace::{
    SetUserQuotasArgs, UserQuota, UserQuotaArgs, UserSpace, UserSpaceArgs, UserSpaces, ZfsUserQuota,
};
pub use resource::{
    NameError, Resource, ResourceArgs, ResourceMask, ResourceRefusal, ZfsType, check_pool_name, check_resource_name,
};
pub use snapshot::bookmark::Bookmark;
pub use snapshot::create::CreateSnapshotsArgs;
pub use snapshot::destroy::DestroySnapshotsArgs;
pub use snapshot::holds::{HoldSnapshotsArgs, ReleaseHoldsArgs, TemporaryHolds};
pub use snapshot::rename::RenameSnapshotArgs;
pub use snapshot::rollback::RollbackResourceArgs;
pub use snapshot::select::{NewSnapshots, SnapshotTree, Snapshots};
pub use snapshot::{SnapshotOrder, SnapshotsArgs};
pub use truenas_ros::secrets::Secret;
pub use truenas_zfs_ioctl::{
    Errno, EventSeek, ModuleVersion, PoolFeature, PropertyClass, PropertyInfo, Space, block_broken_pipe,
};
pub use zfs::{DEFAULT_HISTORY_PREFIX, OpenArgs, Zfs};
pub use {truenas_nvpair, truenas_zfs_ioctl};
