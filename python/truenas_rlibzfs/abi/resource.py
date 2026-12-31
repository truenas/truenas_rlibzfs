# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""Filesystems and volumes, their mounts and user space."""

from __future__ import annotations

from ctypes import POINTER, Structure, c_bool, c_char_p, c_size_t, c_uint, c_uint32, c_uint64
from enum import IntEnum
from typing import TYPE_CHECKING

from .key import rlibzfs_new_encryption
from .props import rlibzfs_new_prop, rlibzfs_props

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["RLIBZFS_RESOURCE_USER_PROPS", "RLIBZFS_RESOURCE_RECEIVED", "RLIBZFS_RESOURCE_MOUNT_POINT",
    "InheritSource", "MountXattr", "ObjsetType", "Altroot", "UserQuotaType", "rlibzfs_resources", "rlibzfs_user_spaces",
    "rlibzfs_create_resource_args", "rlibzfs_clone_snapshot_args", "rlibzfs_set_resource_properties_args",
    "rlibzfs_inherit_resource_property_args", "rlibzfs_rename_resource_args", "rlibzfs_destroy_resource_args",
    "rlibzfs_mount_options", "rlibzfs_mount_resource_args", "rlibzfs_unmount_resource_args", "rlibzfs_objset_stats",
    "rlibzfs_encryption_info", "rlibzfs_resource", "rlibzfs_resource_args", "rlibzfs_walk_resources_args",
    "rlibzfs_child_resources_args", "rlibzfs_root_filesystems_args", "rlibzfs_user_space_args", "rlibzfs_user_space",
    "rlibzfs_user_quota_args", "rlibzfs_user_quota", "rlibzfs_set_user_quotas_args"]

RLIBZFS_RESOURCE_USER_PROPS = 1
"""For `want` and `mask`: the user properties, whose names hold a colon."""

RLIBZFS_RESOURCE_RECEIVED = 2
"""For `want` and `mask`: the properties that the resource received from send streams, for one more ioctl."""

RLIBZFS_RESOURCE_MOUNT_POINT = 4
"""For `want` and `mask`: where a filesystem or snapshot is mounted, from the mount table."""


class InheritSource(IntEnum):
    """Where the value of a property comes from once the one that is set is cleared."""

    PARENT = 0
    """From the parent, or the default for a property that is not inherited."""
    RECEIVED = 1
    """From the send stream that the resource was received from, if that has one, as `zfs inherit -S` takes it."""


class MountXattr(IntEnum):
    """How a mount keeps extended attributes."""

    UNSET = 0
    """As the `xattr` property says."""
    OFF = 1
    """Not at all."""
    SA = 2
    """In the system attributes of each file."""
    DIR = 3
    """In a hidden directory of each file."""


class ObjsetType(IntEnum):
    """The kind of object set in the kernel."""

    NONE = 0
    """Not told, as for a snapshot that is listed without any property."""
    FILESYSTEM = 2
    """A filesystem or a snapshot of one."""
    VOLUME = 3
    """A volume or a snapshot of one."""


class Altroot(IntEnum):
    """Where a read takes the alternate root of a pool from, which `mountpoint` starts with."""

    CACHED = 0
    """From the handle, which asks the kernel again only after pools came or went. It does not notice a pool that
    another program exported with `zpool export -F` and imported read-only again.
    """
    FRESH = 1
    """From the kernel."""
    KNOWN = 2
    """From `known_altroot`, which is NULL for a pool without one."""


class UserQuotaType(IntEnum):
    """A figure of user accounting: what a user, group or project uses, or the most that it may use. It is in bytes, or
    for the `OBJ` figures in objects.
    """

    USER_USED = 1
    """What a user uses, `userused@`."""
    USER_QUOTA = 2
    """A user's limit, `userquota@`."""
    GROUP_USED = 3
    """What a group uses, `groupused@`."""
    GROUP_QUOTA = 4
    """A group's limit, `groupquota@`."""
    USER_OBJ_USED = 5
    """What a user uses, `userobjused@`."""
    USER_OBJ_QUOTA = 6
    """A user's limit, `userobjquota@`."""
    GROUP_OBJ_USED = 7
    """What a group uses, `groupobjused@`."""
    GROUP_OBJ_QUOTA = 8
    """A group's limit, `groupobjquota@`."""
    PROJECT_USED = 9
    """What a project uses, `projectused@`."""
    PROJECT_QUOTA = 10
    """A project's limit, `projectquota@`."""
    PROJECT_OBJ_USED = 11
    """What a project uses, `projectobjused@`."""
    PROJECT_OBJ_QUOTA = 12
    """A project's limit, `projectobjquota@`."""


class rlibzfs_resources(Structure):
    """A listing of filesystems, volumes and snapshots."""


class rlibzfs_user_spaces(Structure):
    """A listing of what users, groups or projects use, or may use."""


class rlibzfs_create_resource_args(Structure):
    """What `rlibzfs_create_resource()` creates."""

    name: bytes
    """The full name. It has to be given."""
    kind: int  # Type
    """`Type.FILESYSTEM` or `Type.VOLUME`. It has to be given."""
    size: int
    """The size of a volume in bytes, a multiple of its `volblocksize`."""
    props: _Pointer[rlibzfs_new_prop]
    """The properties to set. A volume reserves no space unless its `refreservation` is set, which can be `auto` for all
    that it can write.
    """
    num_props: int
    """How many there are."""
    encryption: _Pointer[rlibzfs_new_encryption]
    """The key that makes it an encryption root, or NULL for the encryption and the key of its parent, which has to be
    loaded. Its `encryption` is `on` unless it is among `props`.
    """
    parents: bool
    """Creates the missing ancestors too, as filesystems. It is then no error when the resource exists already."""
    mount: bool
    """Mounts a new filesystem, and each new ancestor, where its `mountpoint` says. One with `canmount` other than `on`
    is not mounted.
    """


class rlibzfs_clone_snapshot_args(Structure):
    """What `rlibzfs_clone_snapshot()` creates."""

    snapshot: bytes
    """The snapshot. It has to be given."""
    target: bytes
    """The full name of the clone, in the same pool. It has to be given."""
    props: _Pointer[rlibzfs_new_prop]
    """The properties to set, as for `rlibzfs_create_resource()`."""
    num_props: int
    """How many there are."""
    parents: bool
    """Creates the missing ancestors too, as filesystems. It is then no error when the clone exists already."""
    mount: bool
    """Mounts a filesystem, and each new ancestor, as for `rlibzfs_create_resource()`."""


class rlibzfs_set_resource_properties_args(Structure):
    """What `rlibzfs_set_resource_properties()` sets."""

    resource: bytes
    """The filesystem, volume or snapshot. It has to be given."""
    props: _Pointer[rlibzfs_new_prop]
    """The properties to set. A property that is given twice takes its last value."""
    num_props: int
    """How many there are."""
    no_remount: bool
    """Leaves the mounts where they are when `mountpoint` changes or `canmount` turns `off`, until the filesystem is
    next mounted.
    """


class rlibzfs_inherit_resource_property_args(Structure):
    """What `rlibzfs_inherit_resource_property()` clears."""

    resource: bytes
    """The filesystem, volume or snapshot. It has to be given."""
    property: bytes
    """The name of the property. It has to be given."""
    source: int  # InheritSource
    """Where the value then comes from."""


class rlibzfs_rename_resource_args(Structure):
    """What `rlibzfs_rename_resource()` renames."""

    resource: bytes
    """The filesystem or volume. It has to be given."""
    to: bytes
    """Its new full name, in the same pool. It has to be given."""
    parents: bool
    """Creates the missing ancestors of the new name, as filesystems."""
    no_unmount: bool
    """Leaves each mount where it is."""
    force_unmount: bool
    """Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted."""


class rlibzfs_destroy_resource_args(Structure):
    """What `rlibzfs_destroy_resource()` destroys."""

    resource: bytes
    """The filesystem or volume. It has to be given."""
    recursive: bool
    """Destroys everything beneath it and all of the snapshots too, which needs root."""
    clones: bool
    """Destroys the clones of the snapshots too, wherever they are, with everything beneath them. It implies
    `recursive`.
    """
    release_holds: bool
    """Releases the holds of the snapshots first."""
    force_unmount: bool
    """Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted."""
    defer: bool
    """Marks a snapshot that has holds or clones left, so that it is destroyed once the last of them goes, rather than
    failing for it. What it is a snapshot of stays until then.
    """


class rlibzfs_mount_options(Structure):
    """What takes the place of the properties of a filesystem for one mount. The properties then have the source
    `Source.TEMPORARY`. An option that is unset leaves its property as it is.
    """

    atime: int  # Tristate
    """Whether reads update access times."""
    relatime: int  # Tristate
    """Whether they do so only now and then, which counts only while `atime` is on."""
    devices: int  # Tristate
    """Whether device nodes can be opened."""
    exec: int  # Tristate
    """Whether programs can be run."""
    readonly: int  # Tristate
    """Whether the mount is read-only. That of a pool that is imported read-only always is."""
    setuid: int  # Tristate
    """Whether the set-user-ID and set-group-ID bits count."""
    xattr: int  # MountXattr
    """How extended attributes are kept."""


class rlibzfs_mount_resource_args(Structure):
    """What `rlibzfs_mount_resource()` mounts."""

    resource: bytes
    """The filesystem or snapshot. It has to be given."""
    mount_point: bytes | None
    """Where to mount it, or NULL for its `mountpoint`, which a snapshot does not have."""
    options: rlibzfs_mount_options
    """What takes the place of its properties."""
    force: bool
    """Mounts a filesystem with `canmount=off`, or a redacted one, too."""
    load_key: bool
    """Loads the key of an encrypted filesystem from its `keylocation` when it is not loaded."""
    recursive: bool
    """Mounts the filesystems beneath it too, each that `zfs mount -a` would mount."""


class rlibzfs_unmount_resource_args(Structure):
    """What `rlibzfs_unmount_resource()` unmounts."""

    resource: bytes
    """The filesystem or snapshot. It has to be given."""
    mount_point: bytes | None
    """The mount point of the one mount to unmount, or NULL for each mount of the resource."""
    recursive: bool
    """Unmounts the filesystems beneath it too, but for those with `mountpoint=legacy`."""
    force: bool
    """Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted."""
    lazy: bool
    """Detaches what is busy, which is then unmounted once it no longer is."""
    unload_key: bool
    """Unloads the key of each encryption root among them afterwards."""


class rlibzfs_objset_stats(Structure):
    """What the kernel tells of a resource without reading any property."""

    guid: int
    """The GUID."""
    creation_txg: int
    """The transaction group that the resource was created in."""
    objset_type: int  # ObjsetType
    """The kind of object set."""
    is_snapshot: bool
    """Whether the resource is a snapshot."""
    inconsistent: bool
    """Whether the resource is being received."""
    redacted: bool
    """Whether the resource was received from a redacted stream."""
    num_clones: int
    """How many clones a snapshot has."""
    origin: bytes | None
    """The snapshot that a clone was created from, or NULL."""
    encrypted: int  # Tristate
    """Whether the resource is encrypted, which only the ZFS of TrueNAS tells."""


class rlibzfs_encryption_info(Structure):
    """How a resource is encrypted."""

    encryption_root: bytes
    """The encryption root, whose key wraps the resource's keys."""
    is_root: bool
    """Whether the resource is its own encryption root."""
    key_location: bytes | None
    """The `keylocation` of an encryption root, or NULL for any other resource."""
    key_loaded: bool
    """Whether the key is loaded."""


class rlibzfs_resource(Structure):
    """A filesystem, volume or snapshot."""

    name: bytes
    """The full name."""
    kind: int  # Type
    """The type."""
    pool_name: bytes
    """The name of its pool."""
    stats: rlibzfs_objset_stats
    """What the kernel tells without reading any property."""
    mask: int
    """The parts of `want` that came, as `RLIBZFS_RESOURCE_*` added up. The resource does not have the others."""
    props: rlibzfs_props
    """The properties that were asked for and that it has."""
    received: _Pointer[rlibzfs_props]
    """The properties that it received from send streams, or NULL unless `RLIBZFS_RESOURCE_RECEIVED` is in `mask`."""
    mount_point: bytes | None
    """Where it is mounted, or NULL when it is not, or unless `RLIBZFS_RESOURCE_MOUNT_POINT` is in `mask`."""
    encryption: _Pointer[rlibzfs_encryption_info]
    """How it is encrypted, or NULL when it is not, or unless the properties of `PropertySet.ENCRYPTION` were asked for.
    """


class rlibzfs_resource_args(Structure):
    """What `rlibzfs_resource()` reads."""

    name: bytes
    """The filesystem, volume, snapshot or pool. It has to be given."""
    props: _Pointer[c_char_p]
    """The names of the properties to read. `type`, `guid`, `createtxg` and `origin` cost nothing. Any other makes the
    kernel build the resource's whole list of properties.
    """
    num_props: int
    """How many there are."""
    all_props: bool
    """Reads every property, whatever `props` names, which also takes one more ioctl, the mount table and the pool's
    alternate root.
    """
    want: int
    """What else to read, as `RLIBZFS_RESOURCE_*` added up."""
    altroot: int  # Altroot
    """Where the pool's alternate root comes from."""
    known_altroot: bytes
    """The pool's alternate root for `Altroot.KNOWN`."""


class rlibzfs_walk_resources_args(Structure):
    """What `rlibzfs_walk_resources()` lists."""

    root: bytes
    """The resource or pool to start at, which comes first. It has to be given."""
    props: _Pointer[c_char_p]
    """The names of the properties to read of each, as for `rlibzfs_resource()`."""
    num_props: int
    """How many there are."""
    all_props: bool
    """Reads every property, whatever `props` names."""
    want: int
    """What else to read of each, as `RLIBZFS_RESOURCE_*` added up."""
    altroot: int  # Altroot
    """Where the pool's alternate root comes from."""
    known_altroot: bytes
    """The pool's alternate root for `Altroot.KNOWN`."""
    snapshots: bool
    """Lists the snapshots too, each filesystem's and volume's before its children."""


class rlibzfs_child_resources_args(Structure):
    """What `rlibzfs_child_resources()` lists."""

    parent: bytes
    """The resource or pool whose children are listed. It has to be given."""
    props: _Pointer[c_char_p]
    """The names of the properties to read of each, as for `rlibzfs_resource()`."""
    num_props: int
    """How many there are."""
    all_props: bool
    """Reads every property, whatever `props` names."""
    want: int
    """What else to read of each, as `RLIBZFS_RESOURCE_*` added up."""
    altroot: int  # Altroot
    """Where the pool's alternate root comes from."""
    known_altroot: bytes
    """The pool's alternate root for `Altroot.KNOWN`."""


class rlibzfs_root_filesystems_args(Structure):
    """What `rlibzfs_root_filesystems()` reads of each pool's root filesystem."""

    props: _Pointer[c_char_p]
    """The names of the properties to read of each, as for `rlibzfs_resource()`."""
    num_props: int
    """How many there are."""
    all_props: bool
    """Reads every property, whatever `props` names."""
    want: int
    """What else to read of each, as `RLIBZFS_RESOURCE_*` added up."""


class rlibzfs_user_space_args(Structure):
    """What `rlibzfs_user_space()` lists."""

    resource: bytes
    """The filesystem or snapshot. It has to be given."""
    quota_type: int  # UserQuotaType
    """The figure. It has to be given."""


class rlibzfs_user_space(Structure):
    """The figure of one user, group or project."""

    xid: int
    """The ID of the user, group or project."""
    value: int
    """The bytes or objects."""


class rlibzfs_user_quota_args(Structure):
    """What `rlibzfs_user_quota()` reads."""

    resource: bytes
    """The filesystem or snapshot. It has to be given."""
    quota_type: int  # UserQuotaType
    """The figure. It has to be given."""
    xid: int
    """The ID of the user, group or project."""


class rlibzfs_user_quota(Structure):
    """A limit for one user, group or project."""

    quota_type: int  # UserQuotaType
    """The figure, which has to be a limit."""
    xid: int
    """The ID of the user, group or project."""
    value: int
    """The most bytes or objects, or 0 for no limit."""


class rlibzfs_set_user_quotas_args(Structure):
    """What `rlibzfs_set_user_quotas()` sets."""

    resource: bytes
    """The filesystem. It has to be given."""
    quotas: _Pointer[rlibzfs_user_quota]
    """The limits. The last one of a figure for an ID counts."""
    num_quotas: int
    """How many there are."""


rlibzfs_create_resource_args._fields_ = [("name", c_char_p), ("kind", c_uint), ("size", c_uint64),
    ("props", POINTER(rlibzfs_new_prop)), ("num_props", c_size_t), ("encryption", POINTER(rlibzfs_new_encryption)),
    ("parents", c_bool), ("mount", c_bool)]
rlibzfs_clone_snapshot_args._fields_ = [("snapshot", c_char_p), ("target", c_char_p),
    ("props", POINTER(rlibzfs_new_prop)), ("num_props", c_size_t), ("parents", c_bool), ("mount", c_bool)]
rlibzfs_set_resource_properties_args._fields_ = [("resource", c_char_p), ("props", POINTER(rlibzfs_new_prop)),
    ("num_props", c_size_t), ("no_remount", c_bool)]
rlibzfs_inherit_resource_property_args._fields_ = [("resource", c_char_p), ("property", c_char_p),
    ("source", c_uint)]
rlibzfs_rename_resource_args._fields_ = [("resource", c_char_p), ("to", c_char_p), ("parents", c_bool),
    ("no_unmount", c_bool), ("force_unmount", c_bool)]
rlibzfs_destroy_resource_args._fields_ = [("resource", c_char_p), ("recursive", c_bool), ("clones", c_bool),
    ("release_holds", c_bool), ("force_unmount", c_bool), ("defer", c_bool)]
rlibzfs_mount_options._fields_ = [("atime", c_uint), ("relatime", c_uint), ("devices", c_uint), ("exec", c_uint),
    ("readonly", c_uint), ("setuid", c_uint), ("xattr", c_uint)]
rlibzfs_mount_resource_args._fields_ = [("resource", c_char_p), ("mount_point", c_char_p),
    ("options", rlibzfs_mount_options), ("force", c_bool), ("load_key", c_bool), ("recursive", c_bool)]
rlibzfs_unmount_resource_args._fields_ = [("resource", c_char_p), ("mount_point", c_char_p), ("recursive", c_bool),
    ("force", c_bool), ("lazy", c_bool), ("unload_key", c_bool)]
rlibzfs_objset_stats._fields_ = [("guid", c_uint64), ("creation_txg", c_uint64), ("objset_type", c_uint),
    ("is_snapshot", c_bool), ("inconsistent", c_bool), ("redacted", c_bool), ("num_clones", c_uint64),
    ("origin", c_char_p), ("encrypted", c_uint)]
rlibzfs_encryption_info._fields_ = [("encryption_root", c_char_p), ("is_root", c_bool), ("key_location", c_char_p),
    ("key_loaded", c_bool)]
rlibzfs_resource._fields_ = [("name", c_char_p), ("kind", c_uint), ("pool_name", c_char_p),
    ("stats", rlibzfs_objset_stats), ("mask", c_uint32), ("props", rlibzfs_props), ("received", POINTER(rlibzfs_props)),
    ("mount_point", c_char_p), ("encryption", POINTER(rlibzfs_encryption_info))]
rlibzfs_resource_args._fields_ = [("name", c_char_p), ("props", POINTER(c_char_p)), ("num_props", c_size_t),
    ("all_props", c_bool), ("want", c_uint32), ("altroot", c_uint), ("known_altroot", c_char_p)]
rlibzfs_walk_resources_args._fields_ = [("root", c_char_p), ("props", POINTER(c_char_p)), ("num_props", c_size_t),
    ("all_props", c_bool), ("want", c_uint32), ("altroot", c_uint), ("known_altroot", c_char_p), ("snapshots", c_bool)]
rlibzfs_child_resources_args._fields_ = [("parent", c_char_p), ("props", POINTER(c_char_p)),
    ("num_props", c_size_t), ("all_props", c_bool), ("want", c_uint32), ("altroot", c_uint),
    ("known_altroot", c_char_p)]
rlibzfs_root_filesystems_args._fields_ = [("props", POINTER(c_char_p)), ("num_props", c_size_t),
    ("all_props", c_bool), ("want", c_uint32)]
rlibzfs_user_space_args._fields_ = [("resource", c_char_p), ("quota_type", c_uint)]
rlibzfs_user_space._fields_ = [("xid", c_uint32), ("value", c_uint64)]
rlibzfs_user_quota_args._fields_ = [("resource", c_char_p), ("quota_type", c_uint), ("xid", c_uint32)]
rlibzfs_user_quota._fields_ = [("quota_type", c_uint), ("xid", c_uint32), ("value", c_uint64)]
rlibzfs_set_user_quotas_args._fields_ = [("resource", c_char_p), ("quotas", POINTER(rlibzfs_user_quota)),
    ("num_quotas", c_size_t)]
