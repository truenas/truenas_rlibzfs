// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod clone;
pub(crate) mod create;
pub(crate) mod destroy;
pub(crate) mod encryption;
pub(crate) mod list;
pub(crate) mod mount;
pub(crate) mod mounts;
pub(crate) mod name;
pub(crate) mod props;
pub(crate) mod rename;
pub(crate) mod set;
pub(crate) mod share;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod userspace;

use std::fmt;
use std::path::{Path, PathBuf};

use truenas_zfs_ioctl::{Errno, Ioc, Objset, ObjsetMask, ObjsetStats, ObjsetStatsArgs, ObjsetType};

use crate::error::Error;
use crate::pool::altroot::Altroot;
use crate::props::{ZfsProp, ZfsPropSet, ZfsProps, ZfsTypes};
use crate::zfs::Zfs;
use list::Shared;
use name::check_name;
pub use name::{NameError, check_pool_name, check_resource_name};

/// The type of a resource or bookmark, as pylibzfs's `ZFSType` names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZfsType {
    /// A filesystem.
    Filesystem,
    /// A volume.
    Volume,
    /// A snapshot of a filesystem or a volume.
    Snapshot,
    /// A bookmark of a filesystem or a volume.
    Bookmark,
}

impl ZfsType {
    /// The type as a `zfs_type_t`, to compare with [`PropDesc::types`](crate::PropDesc::types).
    pub fn as_types(self) -> ZfsTypes {
        match self {
            Self::Filesystem => ZfsTypes::FILESYSTEM,
            Self::Volume => ZfsTypes::VOLUME,
            Self::Snapshot => ZfsTypes::SNAPSHOT,
            Self::Bookmark => ZfsTypes::BOOKMARK,
        }
    }
}

impl fmt::Display for ZfsType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Filesystem => "filesystem",
            Self::Volume => "volume",
            Self::Snapshot => "snapshot",
            Self::Bookmark => "bookmark",
        })
    }
}

bitflags::bitflags! {
    /// The parts of a resource beyond the properties in its [`ZfsPropSet`] that a typed call asks for and that it
    /// got, as `statx` takes and returns a mask. The name, kind and fixed statistics come with every answer.
    #[derive(Copy, Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
    pub struct ResourceMask: u32 {
        /// Want/got the user properties, whose names hold a colon, in [`Resource::props`]. They come in the kernel's
        /// whole property list, which costs as much as any property outside the fixed statistics.
        const USER_PROPS = 1 << 0;
        /// Want/got every property received from a send stream, in [`Resource::received`], with one more ioctl. A
        /// resource that never received any has none.
        const RECEIVED = 1 << 1;
        /// Want/got where a filesystem or snapshot is mounted, in [`Resource::mount_point`], from the mount table, as
        /// truenas_pylibzfs's `get_mountpoint` reads it. A volume has none.
        const MOUNT_POINT = 1 << 2;
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Want {
    pub(crate) props: ZfsPropSet,
    pub(crate) mask: ResourceMask,
}

impl Want {
    pub(crate) fn raw(&self) -> ObjsetMask {
        let listed = self
            .props
            .difference(ZfsPropSet::STATS.union(ZfsPropSet::ZPL))
            .without(ZfsProp::Mounted);
        let mut raw = ObjsetMask::empty();
        raw.set(
            ObjsetMask::PROPS,
            !listed.is_empty() || self.mask.contains(ResourceMask::USER_PROPS),
        );
        raw.set(
            ObjsetMask::ZPLPROPS,
            !self.props.intersection(ZfsPropSet::ZPL).is_empty(),
        );
        raw.set(ObjsetMask::RECVD_PROPS, self.mask.contains(ResourceMask::RECEIVED));
        raw
    }
}

/// A resource with the parts of it that were asked for and that it has.
#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub(crate) name: String,
    pub(crate) kind: ZfsType,
    pub(crate) stats: ObjsetStats,
    pub(crate) props: ZfsProps,
    pub(crate) received: Option<ZfsProps>,
    pub(crate) mount_point: Option<PathBuf>,
    pub(crate) mask: ResourceMask,
}

impl Resource {
    /// The full name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The kind.
    pub fn kind(&self) -> ZfsType {
        self.kind
    }

    /// The name of the pool it is in.
    pub fn pool_name(&self) -> &str {
        pool_of(&self.name)
    }

    /// The fixed statistics.
    pub fn stats(&self) -> &ObjsetStats {
        &self.stats
    }

    /// The parts the answer holds, which can be fewer than were asked for.
    pub fn mask(&self) -> ResourceMask {
        self.mask
    }

    /// Where the first mount of the filesystem or snapshot in the caller's mount namespace is, which can be other
    /// than its `mountpoint`, such as for a temporary mount. `None` when it is not mounted, or when
    /// [`ResourceMask::MOUNT_POINT`] was not asked for or does not apply, which [`Resource::mask`] tells.
    pub fn mount_point(&self) -> Option<&Path> {
        self.mount_point.as_deref()
    }

    /// The properties that were asked for and that apply to the resource, as `zfs get` shows them, with the user
    /// properties when [`ResourceMask::USER_PROPS`] was asked for. A `mountpoint` carries the pool's `altroot` in
    /// front, as the mounted filesystem does. A property that the first mount of a filesystem or snapshot contradicts
    /// with an option, such as `readonly` on a filesystem mounted read-only, has the mount's value and
    /// [`Source::Temporary`](crate::Source::Temporary). `nbmand` is the exception: a filesystem remounted with `mand`
    /// by hand keeps its own value, since statmount does not report that flag.
    pub fn props(&self) -> &ZfsProps {
        &self.props
    }

    /// The properties received from a send stream, each with [`Source::Received`](crate::Source::Received), as
    /// `zfs get -o received` shows them. A `mountpoint` carries the pool's `altroot` in front, as in
    /// [`Resource::props`], and a read-only property is left out. `None` unless [`ResourceMask::RECEIVED`] was asked
    /// for and the resource received some.
    pub fn received(&self) -> Option<&ZfsProps> {
        self.received.as_ref()
    }
}

/// What [`Zfs::resource`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ResourceArgs<'a> {
    /// The full name of the filesystem, volume or snapshot.
    pub name: &'a str,
    /// The properties wanted. The narrowest set that holds what the caller reads costs the least, as
    /// [`ZfsPropSet`] explains, and the default is none.
    pub props: ZfsPropSet,
    /// The other parts wanted.
    pub want: ResourceMask,
    /// Where the pool's alternate root comes from, which `mountpoint` needs.
    pub altroot: Altroot<'a>,
}

impl Zfs {
    /// Returns a filesystem, volume or snapshot with the properties and parts that `args` asks for
    /// (`ZFS_IOC_OBJSET_STATS`, and more ioctls for some properties and parts). With nothing asked for, or only the
    /// properties that come with the fixed statistics, the kernel reads only those, as for [`Zfs::resource_exists`].
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] with [`ResourceRefusal::BadName`] for a name that no filesystem, volume or snapshot
    /// can have, which libzfs refuses before it asks the kernel (`zfs_open`), [`Error::Ioctl`] with `ENOENT` when
    /// there is no such resource, and [`Error::Mounts`] when the mount table cannot be read.
    pub fn resource(&self, args: &ResourceArgs<'_>) -> Result<Resource, Error> {
        self.read_resource(args, &mut Shared::new(self, args.altroot))
    }

    pub(crate) fn stored_resource(&self, args: &ResourceArgs<'_>) -> Result<Resource, Error> {
        self.read_resource(args, &mut Shared::new(self, args.altroot).stored())
    }

    pub(crate) fn read_resource(&self, args: &ResourceArgs<'_>, shared: &mut Shared<'_>) -> Result<Resource, Error> {
        let types = ZfsTypes::FILESYSTEM | ZfsTypes::VOLUME | ZfsTypes::SNAPSHOT;
        check_name(args.name, types, false)?;
        let want = Want {
            props: args.props,
            mask: args.want,
        };
        let objset = self.device().objset_stats(&ObjsetStatsArgs {
            name: args.name,
            want: want.raw(),
        })?;
        shared.resource(Ioc::ObjsetStats, objset, &want)
    }

    /// Whether a filesystem, volume or snapshot has the name, from one `ZFS_IOC_OBJSET_STATS` that asks for no
    /// properties, so that the kernel reads only the fixed statistics (`zfs_ioc_objset_stats_impl`,
    /// `module/zfs/zfs_ioctl.c`). It is the call `lzc_exists` makes, but a failure other than `ENOENT` is returned
    /// rather than read as `false`.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] with [`ResourceRefusal::BadName`] for a name that no filesystem, volume or snapshot
    /// can have, such as a bookmark's, before the kernel is asked, as for [`Zfs::resource`]. [`Error::Ioctl`] when the
    /// kernel fails the call with anything but `ENOENT`, such as `EAGAIN` for a name in a suspended pool
    /// (`pool_status_check`, `module/zfs/zfs_ioctl.c`).
    pub fn resource_exists(&self, name: &str) -> Result<bool, Error> {
        check_name(
            name,
            ZfsTypes::FILESYSTEM | ZfsTypes::VOLUME | ZfsTypes::SNAPSHOT,
            false,
        )?;
        Ok(self.objset_if_any(name, ObjsetMask::empty())?.is_some())
    }

    pub(crate) fn objset_if_any(&self, name: &str, want: ObjsetMask) -> Result<Option<Objset>, Error> {
        match self.device().objset_stats(&ObjsetStatsArgs { name, want }) {
            Ok(objset) => Ok(Some(objset)),
            Err(e) if e.errno() == Some(Errno::ENOENT) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}

/// Why a call refuses a resource before it asks the kernel to change it, or for a read, to read it, in
/// [`Error::ResourceRefused`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum ResourceRefusal {
    /// A filesystem or volume has the name. [`Error::errno`] returns `EEXIST` for it, as the kernel does.
    Exists,
    /// The name is a pool's, whose root dataset comes and goes with the pool.
    IsPool,
    /// The named parent does not exist. [`Error::errno`] returns `ENOENT` for it, as the kernel does.
    NoParent(String),
    /// The named parent, or the deepest ancestor that exists when the missing ones are created, is not a filesystem.
    ParentNotFilesystem(String),
    /// The name is not one the resource can have.
    BadName(NameError),
    /// The name is not in the pool of the named resource, which the call needs it to be in. [`Error::errno`]
    /// returns `EXDEV` for it, as the kernel does.
    OtherPool(String),
    /// The call names the snapshot of the same filesystem or volume as the named one, and takes one snapshot of
    /// each. [`Error::errno`] returns `EXDEV` for it, as the kernel does.
    SameResource(String),
    /// The snapshot's new name is not one of the named resource, whose snapshot it is.
    OtherResource(String),
    /// The tag of a hold is 256 bytes or longer. The kernel refuses a longer one, but takes one of exactly 256 and
    /// then cannot store it, and its sync thread stops there, so that the pool syncs nothing more until a reboot
    /// (`dsl_dataset_user_hold_check_one`, `module/zfs/dsl_userhold.c`).
    TagTooLong,
    /// The snapshot has no hold with the given tag, or for a tree or resource, none of its snapshots has one.
    /// [`Error::errno`] returns `ESRCH` for it, as `zfs release` does.
    NoSuchHold(String),
    /// The filesystem has `canmount=off`, and the mount is not forced.
    CanmountOff,
    /// The resource is redacted, and the mount is not forced.
    Redacted,
    /// The resource has the `mountpoint` named, `none` or `legacy`, or `-` for a snapshot or volume, and the call
    /// names no mount point of its own.
    NoMountpoint(String),
    /// The named mount point is not an absolute path, or is `/`.
    BadMountPoint(String),
    /// The resource is encrypted, its key is not loaded, and the call does not load it.
    KeyNotLoaded,
    /// The named directory to mount on is not empty, and the filesystem's `overlay` is off.
    NotEmpty(String),
    /// The resource has no mount at the named mount point.
    NotMountedAt(String),
    /// The filesystem or volume has the named children or snapshots, which only a recursive destroy destroys.
    /// [`Error::errno`] returns `EEXIST` for it, as the kernel does for children.
    HasDependents(Vec<String>),
    /// Snapshots of the tree have the named clones outside it, which only a destroy of clones destroys.
    /// [`Error::errno`] returns `EEXIST` for it, as the kernel does for a snapshot with clones.
    HasClones(Vec<String>),
    /// What the call would destroy is mounted at the named mount points, deepest first, and the call does not unmount
    /// it. A snapshot in `.zfs/snapshot` is not named, since it goes with the mount of its filesystem.
    /// [`Error::errno`] returns `EBUSY` for it, as the kernel does.
    Mounted(Vec<PathBuf>),
    /// The new name is the one the resource has already.
    SameName,
    /// The new name is beneath the named resource, which is the one renamed.
    BeneathItself(String),
}

impl ResourceRefusal {
    pub(crate) fn errno(&self) -> Option<Errno> {
        match self {
            Self::NoParent(_) => Some(Errno::ENOENT),
            Self::Exists | Self::HasDependents(_) | Self::HasClones(_) => Some(Errno::EEXIST),
            Self::OtherPool(_) | Self::SameResource(_) => Some(Errno::EXDEV),
            Self::NoSuchHold(_) => Some(Errno::ESRCH),
            Self::Mounted(_) => Some(Errno::EBUSY),
            _ => None,
        }
    }
}

pub(crate) fn resource_refused(resource: &str, reason: ResourceRefusal) -> Error {
    Error::ResourceRefused {
        resource: resource.to_owned(),
        reason,
    }
}

impl fmt::Display for ResourceRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exists => f.write_str("exists"),
            Self::IsPool => f.write_str("is a pool's name, whose root dataset comes and goes with the pool"),
            Self::NoParent(parent) => write!(f, "has no parent {parent:?}"),
            Self::ParentNotFilesystem(parent) => write!(f, "would be under {parent:?}, which is not a filesystem"),
            Self::BadName(why) => write!(f, "cannot have the name: {why}"),
            Self::OtherPool(other) => write!(f, "is not in the pool of {other:?}"),
            Self::SameResource(other) => write!(f, "is a snapshot of the same resource as {other:?}"),
            Self::OtherResource(resource) => write!(f, "is not a snapshot of {resource:?}"),
            Self::TagTooLong => f.write_str("cannot be held with a tag of 256 bytes or more"),
            Self::NoSuchHold(tag) => write!(f, "has no hold with the tag {tag:?}"),
            Self::CanmountOff => f.write_str("has canmount=off, and the mount is not forced"),
            Self::Redacted => f.write_str("is redacted, and the mount is not forced"),
            Self::NoMountpoint(value) => write!(f, "has mountpoint {value:?}, and the call names no mount point"),
            Self::BadMountPoint(point) => {
                write!(
                    f,
                    "cannot be mounted at {point:?}, which is not an absolute path other than /"
                )
            }
            Self::KeyNotLoaded => f.write_str("is encrypted, and its key is not loaded"),
            Self::NotEmpty(point) => write!(
                f,
                "cannot be mounted on {point:?}, which is not empty, with overlay off"
            ),
            Self::NotMountedAt(point) => write!(f, "has no mount at {point:?}"),
            Self::HasDependents(names) => write!(f, "has children or snapshots, which only -r destroys: {names:?}"),
            Self::HasClones(names) => write!(f, "has clones outside it, which only -R destroys: {names:?}"),
            Self::Mounted(points) => write!(f, "has mounts, which the call does not unmount: {points:?}"),
            Self::SameName => f.write_str("is the name the resource has already"),
            Self::BeneathItself(resource) => write!(f, "is beneath {resource:?}, which cannot move beneath itself"),
        }
    }
}

pub(crate) fn pool_of(name: &str) -> &str {
    name.split(['/', '@', '#']).next().unwrap_or(name)
}

pub(crate) fn kind_of(ioc: Ioc, name: &str, stats: &ObjsetStats) -> Result<(ZfsType, Option<ZfsType>), Error> {
    let head = match stats.objset_type {
        ObjsetType::Filesystem => Some(ZfsType::Filesystem),
        ObjsetType::Volume => Some(ZfsType::Volume),
        ObjsetType::Other(_) => None,
    };
    match (stats.is_snapshot, head) {
        (true, head) => Ok((ZfsType::Snapshot, head)),
        (false, Some(kind)) => Ok((kind, head)),
        (false, None) if untyped_receive(stats) => Err(Error::BeingReceived(name.to_owned())),
        (false, None) => Err(Error::BadReply {
            ioc,
            what: "an objset that is neither a filesystem, a volume nor a snapshot",
        }),
    }
}

pub(crate) const DMU_OST_ZFS: u32 = 2;
pub(crate) const DMU_OST_ZVOL: u32 = 3;

/// Whether a receive has created the objset and not yet given it a kind, as a raw receive does until the objset's
/// first block arrives. libzfs refuses to open one with `EBUSY` (`make_dataset_handle_common`,
/// `lib/libzfs/libzfs_dataset.c`).
pub(crate) fn untyped_receive(stats: &ObjsetStats) -> bool {
    const DMU_OST_OTHER: u32 = 4;
    !stats.is_snapshot
        && stats.inconsistent
        && !matches!(
            stats.objset_type,
            ObjsetType::Filesystem | ObjsetType::Volume | ObjsetType::Other(DMU_OST_OTHER)
        )
}
