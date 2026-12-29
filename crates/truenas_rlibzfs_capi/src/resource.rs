// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Reading filesystems, volumes and snapshots.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::truenas_zfs_ioctl::{ObjsetStats, ObjsetType};
use truenas_rlibzfs::{
    Altroot, ChildResourcesArgs, EncryptionInfo, Error, Resource, ResourceArgs, ResourceMask, RootFilesystemsArgs,
    WalkResourcesArgs,
};

use crate::block::Arena;
use crate::call::{Fail, answer, close, opened, pointer, result};
use crate::give::{Give, give, rlibzfs_tristate};
use crate::handle::{library, rlibzfs};
use crate::listing::{Listing, listing};
use crate::props::{prop_set, rlibzfs_props};
use crate::tables::rlibzfs_type;
use crate::take::{Take, arg, listed, take, unknown_flag};

/// For `want` and `mask`: the user properties, whose names hold a colon.
pub const RLIBZFS_RESOURCE_USER_PROPS: u32 = 1;
/// For `want` and `mask`: the properties that the resource received from send streams, for one more ioctl.
pub const RLIBZFS_RESOURCE_RECEIVED: u32 = 2;
/// For `want` and `mask`: where a filesystem or snapshot is mounted, from the mount table.
pub const RLIBZFS_RESOURCE_MOUNT_POINT: u32 = 4;

const _: () = {
    assert!(ResourceMask::USER_PROPS.bits() == RLIBZFS_RESOURCE_USER_PROPS);
    assert!(ResourceMask::RECEIVED.bits() == RLIBZFS_RESOURCE_RECEIVED);
    assert!(ResourceMask::MOUNT_POINT.bits() == RLIBZFS_RESOURCE_MOUNT_POINT);
    assert!(ResourceMask::all().bits() == 7);
};

impl Take<ResourceMask> for u32 {
    unsafe fn take(self) -> Result<ResourceMask, Fail> {
        ResourceMask::from_bits(self).ok_or_else(|| unknown_flag(self))
    }
}

/// Where a read takes the alternate root of a pool from, which `mountpoint` starts with.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_altroot {
    /// From the handle, which asks the kernel again only after pools came or went. It does not notice a pool that
    /// another program exported with `zpool export -F` and imported read-only again.
    RLIBZFS_ALTROOT_CACHED = 0,
    /// From the kernel.
    RLIBZFS_ALTROOT_FRESH = 1,
    /// From `known_altroot`, which is NULL for a pool without one.
    RLIBZFS_ALTROOT_KNOWN = 2,
}

unsafe fn root_of<'a>(
    altroot: MaybeUninit<rlibzfs_altroot>,
    known_altroot: *const c_char,
) -> Result<Altroot<'a>, Fail> {
    use rlibzfs_altroot::*;
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let known: Option<&str> = arg!(known_altroot);
        let values = [
            (RLIBZFS_ALTROOT_CACHED, Altroot::Cached),
            (RLIBZFS_ALTROOT_FRESH, Altroot::Fresh),
            (RLIBZFS_ALTROOT_KNOWN, Altroot::Known(known)),
        ];
        listed(altroot, &values).map_err(|fail| fail.at("altroot"))
    }
}

/// The kind of object set in the kernel.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_objset_type {
    /// Not told, as for a snapshot that is listed without any property.
    RLIBZFS_OBJSET_TYPE_NONE = 0,
    /// A filesystem or a snapshot of one.
    RLIBZFS_OBJSET_TYPE_FILESYSTEM = 2,
    /// A volume or a snapshot of one.
    RLIBZFS_OBJSET_TYPE_VOLUME = 3,
}

impl Give for ObjsetType {
    type C = MaybeUninit<rlibzfs_objset_type>;

    fn give(&self, _: &mut Arena) -> MaybeUninit<rlibzfs_objset_type> {
        crate::give::state(match self {
            Self::Filesystem => rlibzfs_objset_type::RLIBZFS_OBJSET_TYPE_FILESYSTEM as u32,
            Self::Volume => rlibzfs_objset_type::RLIBZFS_OBJSET_TYPE_VOLUME as u32,
            Self::Other(number) => *number,
        })
    }
}

/// What the kernel tells of a resource without reading any property.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_objset_stats {
    /// The GUID.
    pub guid: u64,
    /// The transaction group that the resource was created in.
    pub creation_txg: u64,
    /// The kind of object set.
    pub objset_type: MaybeUninit<rlibzfs_objset_type>,
    /// Whether the resource is a snapshot.
    pub is_snapshot: bool,
    /// Whether the resource is being received.
    pub inconsistent: bool,
    /// Whether the resource was received from a redacted stream.
    pub redacted: bool,
    /// How many clones a snapshot has.
    pub num_clones: u64,
    /// The snapshot that a clone was created from, or NULL.
    pub origin: *const c_char,
    /// Whether the resource is encrypted, which only the ZFS of TrueNAS tells.
    pub encrypted: rlibzfs_tristate,
}

give!(ObjsetStats => rlibzfs_objset_stats {
    guid, creation_txg, objset_type, is_snapshot, inconsistent, redacted, num_clones, origin, encrypted,
});

/// How a resource is encrypted.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_encryption_info {
    /// The encryption root, whose key wraps the resource's keys.
    pub encryption_root: *const c_char,
    /// Whether the resource is its own encryption root.
    pub is_root: bool,
    /// The `keylocation` of an encryption root, or NULL for any other resource.
    pub key_location: *const c_char,
    /// Whether the key is loaded.
    pub key_loaded: bool,
}

give!(EncryptionInfo => rlibzfs_encryption_info { encryption_root, is_root, key_location, key_loaded });

/// A filesystem, volume or snapshot.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_resource {
    /// The full name.
    pub name: *const c_char,
    /// The type.
    pub kind: rlibzfs_type,
    /// The name of its pool.
    pub pool_name: *const c_char,
    /// What the kernel tells without reading any property.
    pub stats: rlibzfs_objset_stats,
    /// The parts of `want` that came, as `RLIBZFS_RESOURCE_*` added up. The resource does not have the others.
    pub mask: u32,
    /// The properties that were asked for and that it has.
    pub props: rlibzfs_props,
    /// The properties that it received from send streams, or NULL unless `RLIBZFS_RESOURCE_RECEIVED` is in `mask`.
    pub received: *const rlibzfs_props,
    /// Where it is mounted, or NULL when it is not, or unless `RLIBZFS_RESOURCE_MOUNT_POINT` is in `mask`.
    pub mount_point: *const c_char,
    /// How it is encrypted, or NULL when it is not, or unless the properties of `RLIBZFS_SET_ENCRYPTION` were asked
    /// for.
    pub encryption: *const rlibzfs_encryption_info,
}

impl Give for Resource {
    type C = rlibzfs_resource;

    fn give(&self, arena: &mut Arena) -> rlibzfs_resource {
        rlibzfs_resource {
            name: self.name().give(arena),
            kind: self.kind().give(arena),
            pool_name: self.pool_name().give(arena),
            stats: self.stats().give(arena),
            mask: self.mask().bits(),
            props: self.props().give(arena),
            received: self.received().give(arena),
            mount_point: self.mount_point().give(arena),
            encryption: self.encryption().give(arena),
        }
    }
}

/// What `rlibzfs_resource()` reads.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_resource_args {
    /// The filesystem, volume, snapshot or pool. It has to be given.
    pub name: *const c_char,
    /// The names of the properties to read. `type`, `guid`, `createtxg` and `origin` cost nothing. Any other makes the
    /// kernel build the resource's whole list of properties.
    pub props: *const *const c_char,
    /// How many there are.
    pub num_props: usize,
    /// Reads every property, whatever `props` names, which also takes one more ioctl, the mount table and the pool's
    /// alternate root.
    pub all_props: MaybeUninit<bool>,
    /// What else to read, as `RLIBZFS_RESOURCE_*` added up.
    pub want: u32,
    /// Where the pool's alternate root comes from.
    pub altroot: MaybeUninit<rlibzfs_altroot>,
    /// The pool's alternate root for `RLIBZFS_ALTROOT_KNOWN`.
    pub known_altroot: *const c_char,
}

/// Reads one filesystem, volume or snapshot. A pool's name reads its root filesystem.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_resource(
    zfs: *const rlibzfs,
    args: *const rlibzfs_resource_args,
) -> *mut rlibzfs_resource {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe {
        let args = take!(args, rlibzfs_resource_args => ResourceArgs {
            name, want;
            props: prop_set(props, num_props, all_props),
            altroot: root_of(altroot, known_altroot),
        });
        Ok(library(zfs)?.resource(&args)?)
    })
}

/// Whether a filesystem, volume or snapshot has the name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_resource_exists(zfs: *const rlibzfs, name: *const c_char, exists: *mut bool) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe { answer(exists, || Ok(library(zfs)?.resource_exists(arg!(name))?)) }
}

type Items = Box<dyn Iterator<Item = Result<Resource, Error>>>;

/// A listing of filesystems, volumes and snapshots.
#[derive(Debug)]
pub struct rlibzfs_resources {
    list: Listing<Items, Resource>,
}

impl rlibzfs_resources {
    pub(crate) unsafe fn open<I: Iterator<Item = Result<Resource, Error>> + 'static>(
        zfs: *const rlibzfs,
        open: impl FnOnce(&'static truenas_rlibzfs::Zfs) -> Result<I, Error>,
    ) -> Result<Self, Fail> {
        // SAFETY: the caller keeps the header's rules.
        let list = unsafe { Listing::open(zfs, |zfs| Ok(Box::new(open(zfs)?) as Items)) }?;
        Ok(Self { list })
    }
}

/// What `rlibzfs_walk_resources()` lists.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_walk_resources_args {
    /// The resource or pool to start at, which comes first. It has to be given.
    pub root: *const c_char,
    /// The names of the properties to read of each, as for `rlibzfs_resource()`.
    pub props: *const *const c_char,
    /// How many there are.
    pub num_props: usize,
    /// Reads every property, whatever `props` names.
    pub all_props: MaybeUninit<bool>,
    /// What else to read of each, as `RLIBZFS_RESOURCE_*` added up.
    pub want: u32,
    /// Where the pool's alternate root comes from.
    pub altroot: MaybeUninit<rlibzfs_altroot>,
    /// The pool's alternate root for `RLIBZFS_ALTROOT_KNOWN`.
    pub known_altroot: *const c_char,
    /// Lists the snapshots too, each filesystem's and volume's before its children.
    pub snapshots: MaybeUninit<bool>,
}

/// Lists a resource and everything beneath it. After an item that failed it goes on with the rest.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_walk_resources(
    zfs: *const rlibzfs,
    args: *const rlibzfs_walk_resources_args,
) -> *mut rlibzfs_resources {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let args = take!(args, rlibzfs_walk_resources_args => WalkResourcesArgs {
            root, want, snapshots;
            props: prop_set(props, num_props, all_props),
            altroot: root_of(altroot, known_altroot),
        });
        rlibzfs_resources::open(zfs, |zfs| zfs.walk_resources(&args))
    })
}

/// What `rlibzfs_child_resources()` lists.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_child_resources_args {
    /// The resource or pool whose children are listed. It has to be given.
    pub parent: *const c_char,
    /// The names of the properties to read of each, as for `rlibzfs_resource()`.
    pub props: *const *const c_char,
    /// How many there are.
    pub num_props: usize,
    /// Reads every property, whatever `props` names.
    pub all_props: MaybeUninit<bool>,
    /// What else to read of each, as `RLIBZFS_RESOURCE_*` added up.
    pub want: u32,
    /// Where the pool's alternate root comes from.
    pub altroot: MaybeUninit<rlibzfs_altroot>,
    /// The pool's alternate root for `RLIBZFS_ALTROOT_KNOWN`.
    pub known_altroot: *const c_char,
}

/// Lists the filesystems and volumes directly beneath a resource, in no order. It ends after an item that failed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_child_resources(
    zfs: *const rlibzfs,
    args: *const rlibzfs_child_resources_args,
) -> *mut rlibzfs_resources {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let args = take!(args, rlibzfs_child_resources_args => ChildResourcesArgs {
            parent, want;
            props: prop_set(props, num_props, all_props),
            altroot: root_of(altroot, known_altroot),
        });
        rlibzfs_resources::open(zfs, |zfs| zfs.child_resources(&args))
    })
}

/// What `rlibzfs_root_filesystems()` reads of each pool's root filesystem.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_root_filesystems_args {
    /// The names of the properties to read of each, as for `rlibzfs_resource()`.
    pub props: *const *const c_char,
    /// How many there are.
    pub num_props: usize,
    /// Reads every property, whatever `props` names.
    pub all_props: MaybeUninit<bool>,
    /// What else to read of each, as `RLIBZFS_RESOURCE_*` added up.
    pub want: u32,
}

/// Lists the root filesystem of each imported pool. After an item that failed it goes on with the rest.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_root_filesystems(
    zfs: *const rlibzfs,
    args: *const rlibzfs_root_filesystems_args,
) -> *mut rlibzfs_resources {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let args = take!(args, rlibzfs_root_filesystems_args => RootFilesystemsArgs {
            want;
            props: prop_set(props, num_props, all_props),
        });
        rlibzfs_resources::open(zfs, |zfs| zfs.root_filesystems(&args))
    })
}

/// The next resource, which lasts until the next read or the close.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_resources_read(list: *mut rlibzfs_resources) -> *const rlibzfs_resource {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { listing(list)?.list.read() })
}

/// Ends a listing. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_resources_close(list: *mut rlibzfs_resources) {
    // SAFETY: the caller keeps the header's rules.
    unsafe { close(list) };
}

#[cfg(test)]
mod tests;
