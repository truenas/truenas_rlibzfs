// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::path::PathBuf;
use std::{fmt, io};

use truenas_zfs_ioctl::{Errno, Ioc};

use crate::pool::import::ImportError;
use crate::pool::topology::DeviceRefusal;
use crate::pool::vdevs::PoolRefusal;
use crate::props::PropertyRefusal;
use crate::replication::ReplicationError;
use crate::resource::ResourceRefusal;
use crate::resource::destroy::DestroyFailure;
use crate::resource::encryption::KeyRefusal;

/// What went wrong.
#[derive(Debug)]
pub enum Error {
    /// An ioctl, or opening the module, failed.
    Ioctl(truenas_zfs_ioctl::Error),
    /// No imported pool has the name, which [`Zfs::pool`](crate::Zfs::pool) finds as
    /// [`Zfs::pool_exists`](crate::Zfs::pool_exists) does when it is asked for no part. [`Error::errno`] returns
    /// `ENOENT` for it, as the kernel does when a part is asked for.
    NoSuchPool(String),
    /// The mount table could not be read.
    Mounts(io::Error),
    /// A receive has created the filesystem or volume and not yet given it a kind, which libzfs refuses with `EBUSY`
    /// and [`Error::errno`] returns as `EBUSY`. A listing leaves such a resource out.
    BeingReceived(String),
    /// The kernel returned something this crate cannot read, such as a pool configuration without its vdev tree.
    BadReply {
        /// The ioctl.
        ioc: Ioc,
        /// What was wrong.
        what: &'static str,
    },
    /// A property cannot be set or inherited as asked, and nothing was sent to the kernel.
    PropertyRefused {
        /// The property's name.
        property: String,
        /// Why.
        reason: PropertyRefusal,
    },
    /// The properties were set, but the flags of a mount of the filesystem could not be brought in line with them.
    MountFlags {
        /// Where the filesystem is mounted.
        mount_point: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// A key cannot be loaded or changed as asked, and none was sent to the kernel.
    KeyRefused {
        /// The resource.
        resource: String,
        /// Why.
        reason: KeyRefusal,
    },
    /// A filesystem or snapshot could not be mounted. [`Error::errno`] returns the error of the step that failed.
    Mount {
        /// The resource.
        resource: String,
        /// Where it was to be mounted.
        mount_point: PathBuf,
        /// The error of the step that failed.
        source: io::Error,
    },
    /// A mount of a filesystem or snapshot could not be unmounted. [`Error::errno`] returns the error of the step
    /// that failed.
    Unmount {
        /// The resource.
        resource: String,
        /// The mount point of the mount.
        mount_point: PathBuf,
        /// The error of the step that failed.
        source: io::Error,
    },
    /// A call did what it was asked, but a filesystem it mounts could not be mounted: one that a change of
    /// `mountpoint` or `canmount` unmounted or puts at a new mount point, or a new one created or cloned with
    /// `mount`. [`Error::errno`] returns the errno of `source`.
    NotMounted {
        /// The filesystem.
        resource: String,
        /// Why: the error [`Zfs::mount_resource`](crate::Zfs::mount_resource) gives for it.
        source: Box<Error>,
    },
    /// A destroy destroyed what it could, but each of `failures` is left. [`Error::root_causes`] picks those that
    /// left the others, and [`Error::errno`] returns the error of the first of them.
    NotDestroyed {
        /// The resource the call names.
        resource: String,
        /// Each resource that is left, in the order the destroy came to it.
        failures: Vec<DestroyFailure>,
    },
    /// A call refuses a resource, and nothing was changed, or for a read, read.
    ResourceRefused {
        /// The resource.
        resource: String,
        /// Why.
        reason: ResourceRefusal,
    },
    /// A pool or the vdevs given for it are refused, and nothing was changed. The kernel refused only a scan, whose
    /// reason [`Zfs::scan_pool`](crate::Zfs::scan_pool) then looked for, and nothing was sent to it for the others.
    PoolRefused {
        /// The pool.
        pool: String,
        /// Why.
        reason: PoolRefusal,
    },
    /// A call refuses a device of a pool, and nothing was sent to change the pool.
    DeviceRefused {
        /// The pool.
        pool: String,
        /// The device, as it was named.
        device: String,
        /// Why.
        reason: DeviceRefusal,
    },
    /// A pool could not be imported, or a search for importable pools could not have the kernel describe it.
    /// [`Error::errno`] returns [`ImportError::errno`].
    Import {
        /// The pool's name, as the search found it.
        pool: String,
        /// Why.
        reason: ImportError,
    },
    /// A search for importable pools could not read a path. [`Error::errno`] returns the error of the system call that
    /// failed.
    PoolSearch {
        /// The directory, device or cache file.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// The labels of a device could not be read or cleared. [`Error::errno`] returns the error of the system call that
    /// failed.
    Label(io::Error),
    /// A key file could not be read.
    KeyFile {
        /// The file.
        path: PathBuf,
        /// Why.
        source: io::Error,
    },
    /// No `memfd_secret` memory could be had for a key, which is `ENOSYS` where the kernel has none. A key is never
    /// put in other memory.
    SecretMemory(Errno),
    /// OpenSSL could not make random bytes or derive a key.
    Crypto(Box<dyn std::error::Error + Send + Sync>),
    /// A send or receive failed. [`Error::errno`] returns [`ReplicationError::errno`].
    Replication {
        /// The snapshot sent, or the filesystem or volume received into, or a resume token that cannot be decoded.
        resource: String,
        /// Why.
        reason: ReplicationError,
    },
    /// The call did what it was asked, but the line it logs to the pool's history could not be logged, which
    /// truenas_pylibzfs reports as an error too.
    HistoryNotLogged {
        /// The line.
        message: String,
        /// Why.
        source: truenas_zfs_ioctl::Error,
    },
}

impl Error {
    /// The error number the kernel returned, if it failed an ioctl, and the one it returns for what a refusal found
    /// first: `ENOENT` for [`Error::NoSuchPool`] and [`ResourceRefusal::NoParent`], `EEXIST` for
    /// [`ResourceRefusal::Exists`], [`ResourceRefusal::HasDependents`] and [`ResourceRefusal::HasClones`], `EXDEV` for
    /// [`ResourceRefusal::OtherPool`] and [`ResourceRefusal::SameResource`], `ESRCH` for
    /// [`ResourceRefusal::NoSuchHold`], `EEXIST` for [`KeyRefusal::KeyLoaded`], `EBUSY` for [`Error::BeingReceived`],
    /// [`ResourceRefusal::Mounted`] and [`PoolRefusal::Mounted`], `ENODEV` for [`DeviceRefusal::NotFound`], `ENOTSUP`
    /// for [`PoolRefusal::NoTrimSupport`], `ESRCH` for [`PoolRefusal::NotTrimming`], the kernel's for each
    /// [`PoolRefusal`] of a scan, [`ReplicationError::errno`] for [`Error::Replication`], and [`ImportError::errno`]
    /// for [`Error::Import`]. It is the error of the system call that failed for [`Error::Mount`], [`Error::Unmount`],
    /// [`Error::PoolSearch`] and [`Error::Label`], its source's for [`Error::NotMounted`], and that of the first of
    /// [`Error::root_causes`] for [`Error::NotDestroyed`]. It is `None` for [`Error::HistoryNotLogged`], since the call
    /// it reports did what it was asked.
    pub fn errno(&self) -> Option<Errno> {
        match self {
            Self::Ioctl(e) => e.errno(),
            Self::NoSuchPool(_) => Some(Errno::ENOENT),
            Self::ResourceRefused { reason, .. } => reason.errno(),
            Self::BeingReceived(_) => Some(Errno::EBUSY),
            Self::PoolRefused { reason, .. } => reason.errno(),
            Self::DeviceRefused { reason, .. } => reason.errno(),
            Self::Mount { source, .. }
            | Self::Unmount { source, .. }
            | Self::PoolSearch { source, .. }
            | Self::Label(source) => source.raw_os_error().map(Errno),
            Self::NotMounted { source, .. } => source.errno(),
            Self::NotDestroyed { .. } => self.causes().next().map(|failure| failure.errno),
            Self::KeyRefused { reason, .. } => reason.errno(),
            Self::Replication { reason, .. } => reason.errno(),
            Self::Import { reason, .. } => reason.errno(),
            _ => None,
        }
    }
}

impl Error {
    /// The failures of [`Error::NotDestroyed`] that left the others: each with no failure beneath it, of a snapshot
    /// of its, or of a clone of a snapshot, since a filesystem cannot go while any of those is left. Empty for any
    /// other error.
    pub fn root_causes(&self) -> Vec<&DestroyFailure> {
        self.causes().collect()
    }

    fn causes(&self) -> impl Iterator<Item = &DestroyFailure> {
        let failures = match self {
            Self::NotDestroyed { failures, .. } => &failures[..],
            _ => &[],
        };
        failures.iter().filter(|failure| {
            failure.clones.is_empty()
                && !failures.iter().any(|other| {
                    other
                        .name
                        .strip_prefix(&failure.name)
                        .is_some_and(|rest| rest.starts_with(['/', '@']))
                })
        })
    }
}

impl From<truenas_zfs_ioctl::Error> for Error {
    fn from(e: truenas_zfs_ioctl::Error) -> Self {
        match e {
            truenas_zfs_ioctl::Error::SecretMemory(errno) => Self::SecretMemory(errno),
            e => Self::Ioctl(e),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ioctl(e) => e.fmt(f),
            Self::NoSuchPool(pool) => write!(f, "no imported pool is named {pool:?}"),
            Self::Mounts(_) => f.write_str("cannot read the mount table"),
            Self::BeingReceived(resource) => write!(f, "resource {resource:?} is being received and has no kind yet"),
            Self::BadReply { ioc, what } => write!(f, "{ioc} returned {what}"),
            Self::PropertyRefused { property, reason } => write!(f, "property {property:?} {reason}"),
            Self::MountFlags { mount_point, .. } => {
                write!(f, "cannot update the flags of the mount at {}", mount_point.display())
            }
            Self::KeyRefused { resource, reason } => write!(f, "resource {resource:?} {reason}"),
            Self::Mount {
                resource, mount_point, ..
            } => write!(f, "cannot mount {resource:?} at {}", mount_point.display()),
            Self::Unmount {
                resource, mount_point, ..
            } => write!(f, "cannot unmount {resource:?} from {}", mount_point.display()),
            Self::NotDestroyed { resource, failures } => {
                write!(f, "cannot destroy {resource:?}: {} resources are left", failures.len())
            }
            Self::NotMounted { resource, .. } => {
                write!(
                    f,
                    "the call did what it was asked, but {resource:?} could not be mounted"
                )
            }
            Self::ResourceRefused { resource, reason } => write!(f, "resource {resource:?} {reason}"),
            Self::PoolRefused { pool, reason } => write!(f, "pool {pool:?} {reason}"),
            Self::DeviceRefused { pool, device, reason } => write!(f, "device {device:?} of pool {pool:?} {reason}"),
            Self::Import { pool, reason } => write!(f, "cannot import pool {pool:?}: {reason}"),
            Self::PoolSearch { path, .. } => write!(f, "cannot search {} for pools", path.display()),
            Self::Label(_) => f.write_str("cannot read or clear the labels of a device"),
            Self::KeyFile { path, .. } => write!(f, "cannot read the key file {}", path.display()),
            Self::SecretMemory(errno) => write!(f, "cannot have memfd_secret memory for a key: {errno}"),
            Self::Crypto(_) => f.write_str("OpenSSL failed"),
            Self::Replication { resource, reason } => write!(f, "cannot replicate {resource:?}: {reason}"),
            Self::HistoryNotLogged { message, .. } => {
                write!(
                    f,
                    "the call succeeded, but {message:?} could not be logged to the pool's history"
                )
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Ioctl(e) => e.source(),
            Self::Mounts(source)
            | Self::Label(source)
            | Self::MountFlags { source, .. }
            | Self::Mount { source, .. }
            | Self::Unmount { source, .. }
            | Self::PoolSearch { source, .. }
            | Self::KeyFile { source, .. } => Some(source),
            Self::Crypto(source) => Some(source.as_ref()),
            Self::NotMounted { source, .. } => Some(source.as_ref()),
            Self::HistoryNotLogged { source, .. } => Some(source),
            Self::Replication {
                reason: ReplicationError::Io(source),
                ..
            } => Some(source),
            Self::NoSuchPool(_)
            | Self::BeingReceived(_)
            | Self::BadReply { .. }
            | Self::PropertyRefused { .. }
            | Self::KeyRefused { .. }
            | Self::ResourceRefused { .. }
            | Self::PoolRefused { .. }
            | Self::DeviceRefused { .. }
            | Self::NotDestroyed { .. }
            | Self::Import { .. }
            | Self::Replication { .. }
            | Self::SecretMemory(_) => None,
        }
    }
}
