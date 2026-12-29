// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! The ZFS kernel module's `/dev/zfs` ioctls, sent as the kernel takes them, without libzfs.
//!
//! [`ZfsDevice::open`] checks that the kernel is Linux 6.18 or later, the oldest these crates support, and that the
//! loaded module is a ZFS 2.4 release, because the kernel copies this crate's structures in and out at the offsets of
//! its own release. Then it opens `/dev/zfs`. Each ioctl method of [`ZfsDevice`] sends one ioctl, or one per item for
//! the lists, and returns what the kernel returns: name-value lists as [`NvList`](truenas_nvpair::NvList)s and fixed
//! structures as Rust types. A call that can return more or less of a dataset takes a mask of the parts it wants, as
//! `statx` does, and the answer says which of them the dataset had. Some parts take one more ioctl. A call checks
//! nothing the kernel does not, and fills in no defaults.
//!
//! ```no_run
//! use truenas_zfs_ioctl::{DatasetListArgs, ObjsetMask, ZfsDevice};
//!
//! let dev = ZfsDevice::open()?;
//! for child in dev.dataset_list(&DatasetListArgs { parent: "tank", want: ObjsetMask::ZPLPROPS })? {
//!     let child = child?;
//!     let case = child.zplprops.as_ref().map(|zpl| zpl.lookup::<u64>("casesensitivity")).transpose();
//!     println!("{} {} {:?}", child.name, child.stats.guid, case);
//! }
//! # Ok::<(), truenas_zfs_ioctl::Error>(())
//! ```

mod dataset;
mod device;
mod error;
mod events;
mod kernel;
mod module;
mod pool;
mod program;
mod replication;
mod snapshot;
#[cfg(any(test, feature = "__testing"))]
#[doc(hidden)]
pub mod testing;

/// Entry points for the targets in `fuzz/`, which are not part of the API.
#[cfg(feature = "__fuzz")]
#[doc(hidden)]
pub mod fuzz {
    pub use crate::pool::history::fuzz as history;
}

pub use dataset::create::{CloneArgs, CreateArgs, CreateKind};
pub use dataset::destroy::DestroyArgs;
pub use dataset::key::{ChangeKeyArgs, KeyChange, LoadKeyArgs, WrappingKey};
pub use dataset::rename::RenameArgs;
pub use dataset::set::{InheritPropArgs, SetPropsArgs};
pub use dataset::userspace::{UserAccount, UserspaceArgs, UserspaceBatch, UserspaceOneArgs};
pub use dataset::{DatasetListArgs, Objset, ObjsetList, ObjsetMask, ObjsetStats, ObjsetStatsArgs, ObjsetType};
pub use device::ZfsDevice;
pub use error::{Errno, Error};
pub use events::{EventRecord, EventSeek, EventStream};
pub use kernel::abi::ModuleVersion;
pub use kernel::ioc::Ioc;
pub use kernel::sys::{block_broken_pipe, relay, set_pipe_size};
pub use module::{PoolFeature, PropertyClass, PropertyInfo, PropertyType};
pub use pool::action::{DdtPruneArgs, PoolScrubArgs, PoolSyncArgs, PoolTrimArgs, WaitArgs};
pub use pool::create::{PoolCreateArgs, PoolDestroyArgs, ROOT_DATASET_PROPS};
pub use pool::errlog::ErrorBookmark;
pub use pool::history::{HistoryReader, PoolHistoryArgs};
pub use pool::import::{ImportFlags, PoolExportArgs, PoolImportArgs};
pub use pool::vdev::{VdevAddArgs, VdevAttachArgs, VdevGetPropsArgs, VdevOfflineArgs, VdevOnlineArgs};
pub use pool::{PoolConfigs, PoolGetPropsArgs, PoolSetPropsArgs, PoolStats};
pub use program::{ChannelProgramArgs, DEFAULT_INSTRUCTION_LIMIT, DEFAULT_MEMORY_LIMIT};
pub use replication::recv::{REPLAY_RECORD_LEN, RecvArgs, RecvOutcome};
pub use replication::send::{ResumePoint, SendArgs, SendFlags, SendProgress, SendSpaceArgs};
pub use snapshot::bookmark::{BookmarksArgs, DestroyBookmarksArgs};
pub use snapshot::create::{DestroySnapshotsArgs, SnapshotArgs};
pub use snapshot::holds::{CleanupFd, HoldArgs, ReleaseArgs};
pub use snapshot::rollback::RollbackArgs;
pub use snapshot::{SnapshotListArgs, Space};
pub use truenas_nvpair;
