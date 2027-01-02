# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Filesystems and volumes."""

from __future__ import annotations

from collections.abc import Iterable, Iterator
import ctypes
from dataclasses import dataclass
import itertools
import struct
from typing import TYPE_CHECKING, NamedTuple

from . import abi
from ._call import (
    TYPES,
    Handle,
    Listing,
    NewProps,
    Prop,
    from_c,
    given_names,
    given_props,
    last_error,
    names,
    optional,
    optional_to_c,
    property_set_names,
    props,
    to_c,
    unsigned,
)
from ._key import NewEncryption, given_encryption
from .abi import InheritSource, MountXattr, PropertySet, Tristate, Type, UserQuotaType

if TYPE_CHECKING:
    from ctypes import _Pointer

    type _ReadArgs = (
        abi.rlibzfs_resource_args
        | abi.rlibzfs_walk_resources_args
        | abi.rlibzfs_child_resources_args
        | abi.rlibzfs_root_filesystems_args
        | abi.rlibzfs_snapshots_args
    )

_TRISTATES = {None: Tristate.UNSET, False: Tristate.NO, True: Tristate.YES}

# The layout of a struct rlibzfs_user_space, because `struct` unpacks an array of them faster than ctypes does.
_USER_SPACE = struct.Struct("@IQ")


class EncryptionInfo(NamedTuple):
    """How a resource is encrypted."""

    encryption_root: str
    """The encryption root, whose key wraps the resource's keys."""
    is_root: bool
    """Whether the resource is its own encryption root."""
    key_location: str | None
    """The `keylocation` of an encryption root."""
    key_loaded: bool
    """Whether the key is loaded."""


class Resource(NamedTuple):
    """A filesystem, volume or snapshot."""

    name: str
    """The full name."""
    kind: Type
    """The type."""
    pool_name: str
    """The name of its pool."""
    guid: int
    """The GUID."""
    creation_txg: int
    """The transaction group that it was created in."""
    props: dict[str, Prop]
    """The properties that were asked for and that it has. The name of a user property holds a colon."""
    mount_point: str | None
    """Where it is mounted, if that was asked for."""
    encryption: EncryptionInfo | None
    """How it is encrypted, if that was asked for."""


class UserSpace(NamedTuple):
    """The figure of one user, group or project."""

    xid: int
    """The ID of the user, group or project."""
    value: int
    """The bytes or objects."""


@dataclass(frozen=True, slots=True, kw_only=True)
class UserQuota:
    """What a user, group or project may use of a filesystem."""

    quota_type: UserQuotaType
    """The figure, which has to be a limit."""
    xid: int
    """The ID of the user, group or project."""
    value: int
    """The most bytes or objects, or 0 for no limit."""


@dataclass(frozen=True, slots=True, kw_only=True)
class MountOptions:
    """What a mount takes in place of the resource's properties. None leaves it to the property."""

    atime: bool | None = None
    """Whether reads update access times."""
    relatime: bool | None = None
    """Whether they do so only now and then, which counts only while `atime` is on."""
    devices: bool | None = None
    """Whether device nodes can be opened."""
    exec: bool | None = None
    """Whether programs can be run."""
    readonly: bool | None = None
    """Whether the mount is read-only."""
    setuid: bool | None = None
    """Whether the set-user-ID and set-group-ID bits count."""
    xattr: MountXattr = MountXattr.UNSET
    """How extended attributes are kept."""


def _encryption(info: abi.rlibzfs_encryption_info) -> EncryptionInfo:
    return EncryptionInfo(from_c(info.encryption_root), info.is_root, optional(info.key_location), info.key_loaded)


def _resource(resource: abi.rlibzfs_resource) -> Resource:
    stats = resource.stats
    encryption = resource.encryption
    return Resource(
        from_c(resource.name),
        TYPES[resource.kind],
        from_c(resource.pool_name),
        stats.guid,
        stats.creation_txg,
        props(resource.props),
        optional(resource.mount_point),
        _encryption(encryption.contents) if encryption else None,
    )


def want(args: _ReadArgs, props: Iterable[str], user_props: bool, mount_point: bool, encryption: bool) -> None:
    """Puts what to read of each resource into the arguments."""
    if encryption:
        props = {*props, *property_set_names(PropertySet.ENCRYPTION)}
    args.props, args.num_props = given_names(props)
    args.want = abi.RLIBZFS_RESOURCE_USER_PROPS if user_props else 0
    if mount_point:
        args.want |= abi.RLIBZFS_RESOURCE_MOUNT_POINT


def check_resource_name(*, name: str, kind: Type) -> None:
    """Checks that a resource of the type could have the name, and raises `ZfsError` with the rule that it breaks."""
    if abi.load().rlibzfs_check_resource_name(to_c(name), kind):
        raise last_error()


class ResourceCalls(Handle):
    """The calls on filesystems and volumes."""

    def _resources(self, listing: _Pointer[abi.rlibzfs_resources]) -> Listing[Resource]:
        return Listing(listing, self._lib.rlibzfs_resources_read, self._lib.rlibzfs_resources_close, _resource)

    def resource(
        self,
        *,
        name: str,
        props: Iterable[str] = (),
        user_props: bool = False,
        mount_point: bool = False,
        encryption: bool = False,
    ) -> Resource:
        """Reads a filesystem, volume or snapshot, with the properties that `props` names, and with `user_props` its
        user properties. `mount_point` also reads where it is mounted, and `encryption` how it is encrypted, with the
        properties of `PropertySet.ENCRYPTION`.
        """
        args = abi.rlibzfs_resource_args()
        args.name = to_c(name)
        want(args, props, user_props, mount_point, encryption)
        return self._taken(self._lib.rlibzfs_resource(self._zfs, args), _resource)

    def resource_exists(self, name: str) -> bool:
        """Whether a filesystem, volume or snapshot has the name."""
        exists = ctypes.c_bool()
        self._done(self._lib.rlibzfs_resource_exists(self._zfs, to_c(name), exists))
        return exists.value

    def walk_resources(
        self,
        *,
        root: str,
        props: Iterable[str] = (),
        user_props: bool = False,
        mount_point: bool = False,
        encryption: bool = False,
        snapshots: bool = False,
    ) -> Listing[Resource]:
        """Lists a filesystem or volume and all beneath it, each before its children. With `snapshots` it lists their
        snapshots too. It reads of each what `resource()` reads.
        """
        args = abi.rlibzfs_walk_resources_args()
        args.root = to_c(root)
        want(args, props, user_props, mount_point, encryption)
        args.snapshots = snapshots
        return self._resources(self._lib.rlibzfs_walk_resources(self._zfs, args))

    def child_resources(
        self,
        *,
        parent: str,
        props: Iterable[str] = (),
        user_props: bool = False,
        mount_point: bool = False,
        encryption: bool = False,
    ) -> Listing[Resource]:
        """Lists the filesystems and volumes directly beneath a filesystem, in no order. It reads of each what
        `resource()` reads.
        """
        args = abi.rlibzfs_child_resources_args()
        args.parent = to_c(parent)
        want(args, props, user_props, mount_point, encryption)
        return self._resources(self._lib.rlibzfs_child_resources(self._zfs, args))

    def root_filesystems(
        self,
        *,
        props: Iterable[str] = (),
        user_props: bool = False,
        mount_point: bool = False,
        encryption: bool = False,
    ) -> Listing[Resource]:
        """Lists the root filesystem of each imported pool. It reads of each what `resource()` reads."""
        args = abi.rlibzfs_root_filesystems_args()
        want(args, props, user_props, mount_point, encryption)
        return self._resources(self._lib.rlibzfs_root_filesystems(self._zfs, args))

    def create_resource(
        self,
        *,
        name: str,
        kind: Type = Type.FILESYSTEM,
        size: int = 0,
        props: NewProps | None = None,
        encryption: NewEncryption | None = None,
        parents: bool = False,
        mount: bool = False,
    ) -> None:
        """Creates a filesystem, or a volume of `size` bytes, and mounts nothing unless `mount` is set.

        A volume reserves no space unless `props` has its `refreservation`, which can be `auto` for all that it can
        write. `encryption` makes it an encryption root, and otherwise it has the encryption of its parent. `parents`
        creates its missing ancestors too.
        """
        args = abi.rlibzfs_create_resource_args()
        args.name = to_c(name)
        args.kind = kind
        args.size = unsigned(size)
        args.props, args.num_props = given_props(props)
        args.encryption = given_encryption(encryption)
        args.parents = parents
        args.mount = mount
        self._done(self._lib.rlibzfs_create_resource(self._zfs, args))

    def clone_snapshot(
        self,
        *,
        snapshot: str,
        target: str,
        props: NewProps | None = None,
        parents: bool = False,
        mount: bool = False,
    ) -> None:
        """Creates the filesystem or volume `target` from a snapshot, as `zfs clone` does. The other arguments are those
        of `create_resource()`.
        """
        args = abi.rlibzfs_clone_snapshot_args()
        args.snapshot = to_c(snapshot)
        args.target = to_c(target)
        args.props, args.num_props = given_props(props)
        args.parents = parents
        args.mount = mount
        self._done(self._lib.rlibzfs_clone_snapshot(self._zfs, args))

    def promote_clone(self, clone: str) -> None:
        """Promotes a clone, as `zfs promote` does. It takes over the snapshots of its origin up to the one that it was
        created from, and the origin becomes its clone.
        """
        self._done(self._lib.rlibzfs_promote_clone(self._zfs, to_c(clone)))

    def set_resource_properties(self, *, resource: str, props: NewProps, no_remount: bool = False) -> None:
        """Sets properties of a filesystem, volume or snapshot, as `zfs set` does. `no_remount` leaves its mounts where
        they are.
        """
        args = abi.rlibzfs_set_resource_properties_args()
        args.resource = to_c(resource)
        args.props, args.num_props = given_props(props)
        args.no_remount = no_remount
        self._done(self._lib.rlibzfs_set_resource_properties(self._zfs, args))

    def inherit_resource_property(
        self, *, resource: str, property: str, source: InheritSource = InheritSource.PARENT
    ) -> None:
        """Clears a property that is set on a filesystem, volume or snapshot, as `zfs inherit` does. The value then
        comes from the parent, or with `InheritSource.RECEIVED` from what was received.
        """
        args = abi.rlibzfs_inherit_resource_property_args()
        args.resource = to_c(resource)
        args.property = to_c(property)
        args.source = source
        self._done(self._lib.rlibzfs_inherit_resource_property(self._zfs, args))

    def rename_resource(
        self,
        *,
        resource: str,
        to: str,
        parents: bool = False,
        no_unmount: bool = False,
    ) -> None:
        """Renames a filesystem or volume with everything beneath it to the full name `to`, as `zfs rename` does.
        `parents` creates the missing ancestors of the new name.

        What is mounted is unmounted first and mounted again where it then belongs, unless `no_unmount` leaves the
        mounts where they are.
        """
        args = abi.rlibzfs_rename_resource_args()
        args.resource = to_c(resource)
        args.to = to_c(to)
        args.parents = parents
        args.no_unmount = no_unmount
        self._done(self._lib.rlibzfs_rename_resource(self._zfs, args))

    def destroy_resource(
        self,
        *,
        resource: str,
        recursive: bool = False,
        clones: bool = False,
        release_holds: bool = False,
        unmount: bool = False,
        defer: bool = False,
    ) -> None:
        """Destroys a filesystem or volume, as `zfs destroy` does.

        `recursive` destroys all beneath it and all of the snapshots too, and `clones` their clones as well.
        `release_holds` releases the holds of the snapshots first, and `defer` marks those that still have a hold or a
        clone, which go with the last of them.

        `unmount` unmounts all of that first. Without it anything mounted fails the whole call with
        `Code.RESOURCE_MOUNTED`, and `failures` has the mount points.
        """
        args = abi.rlibzfs_destroy_resource_args()
        args.resource = to_c(resource)
        args.recursive = recursive
        args.clones = clones
        args.release_holds = release_holds
        args.unmount = unmount
        args.defer = defer
        self._done(self._lib.rlibzfs_destroy_resource(self._zfs, args))

    def mount_resource(
        self,
        *,
        resource: str,
        mount_point: str | None = None,
        options: MountOptions = MountOptions(),
        force: bool = False,
        load_key: bool = False,
        recursive: bool = False,
    ) -> tuple[str, ...]:
        """Mounts a filesystem or snapshot, as `zfs mount` does, and returns the names of what it mounted.

        It mounts at `mount_point` or where the `mountpoint` property says. `force` also mounts a filesystem with
        `canmount=off` or a redacted one, `load_key` loads the key from its `keylocation` first, and `recursive` mounts
        the filesystems beneath it too.
        """
        args = abi.rlibzfs_mount_resource_args()
        args.resource = to_c(resource)
        args.mount_point = optional_to_c(mount_point)
        args.options.atime = _TRISTATES[options.atime]
        args.options.relatime = _TRISTATES[options.relatime]
        args.options.devices = _TRISTATES[options.devices]
        args.options.exec = _TRISTATES[options.exec]
        args.options.readonly = _TRISTATES[options.readonly]
        args.options.setuid = _TRISTATES[options.setuid]
        args.options.xattr = options.xattr
        args.force = force
        args.load_key = load_key
        args.recursive = recursive
        mounted = ctypes.POINTER(abi.rlibzfs_names)()
        self._done(self._lib.rlibzfs_mount_resource(self._zfs, args, mounted))
        return self._taken(mounted, lambda found: names(found.items, found.count))

    def unmount_resource(
        self,
        *,
        resource: str,
        mount_point: str | None = None,
        recursive: bool = False,
        lazy: bool = False,
        unload_key: bool = False,
    ) -> tuple[str, ...]:
        """Unmounts a filesystem or snapshot, as `zfs unmount` does, and returns the names of what it unmounted.

        It unmounts each mount of the resource, or with `mount_point` that one alone. `recursive` unmounts the
        filesystems beneath it too. `lazy` detaches what is busy, which is unmounted once it no longer is. `unload_key`
        unloads the key of each encryption root among them afterwards.
        """
        args = abi.rlibzfs_unmount_resource_args()
        args.resource = to_c(resource)
        args.mount_point = optional_to_c(mount_point)
        args.recursive = recursive
        args.lazy = lazy
        args.unload_key = unload_key
        unmounted = ctypes.POINTER(abi.rlibzfs_names)()
        self._done(self._lib.rlibzfs_unmount_resource(self._zfs, args, unmounted))
        return self._taken(unmounted, lambda found: names(found.items, found.count))

    def user_space(self, *, resource: str, quota_type: UserQuotaType) -> Iterator[UserSpace]:
        """Lists a figure of every user, group or project of a filesystem or snapshot that has it."""
        args = abi.rlibzfs_user_space_args()
        args.resource = to_c(resource)
        args.quota_type = quota_type
        count = ctypes.c_size_t()

        def read(listing: _Pointer[abi.rlibzfs_user_spaces]) -> _Pointer[abi.rlibzfs_user_space]:
            return self._lib.rlibzfs_user_spaces_read_many(listing, count)

        def convert(first: abi.rlibzfs_user_space) -> Iterator[UserSpace]:
            figures = ctypes.string_at(ctypes.addressof(first), count.value * _USER_SPACE.size)
            return map(UserSpace._make, _USER_SPACE.iter_unpack(figures))

        listing = self._lib.rlibzfs_user_space(self._zfs, args)
        return itertools.chain.from_iterable(Listing(listing, read, self._lib.rlibzfs_user_spaces_close, convert))

    def user_quota(self, *, resource: str, quota_type: UserQuotaType, xid: int) -> int:
        """Reads one figure of one user, group or project, which is 0 for a limit that is not set."""
        args = abi.rlibzfs_user_quota_args()
        args.resource = to_c(resource)
        args.quota_type = quota_type
        args.xid = unsigned(xid, 4)
        value = ctypes.c_uint64()
        self._done(self._lib.rlibzfs_user_quota(self._zfs, args, value))
        return value.value

    def set_user_quotas(self, *, resource: str, quotas: Iterable[UserQuota]) -> None:
        """Sets what users, groups or projects may use of a filesystem. When the error's `failures` lists some limits,
        the others are set.
        """
        given = list(quotas)
        limits = (abi.rlibzfs_user_quota * len(given))()
        for limit, quota in zip(limits, given):
            limit.quota_type = quota.quota_type
            limit.xid = unsigned(quota.xid, 4)
            limit.value = unsigned(quota.value)
        args = abi.rlibzfs_set_user_quotas_args()
        args.resource = to_c(resource)
        args.quotas = ctypes.cast(limits, ctypes.POINTER(abi.rlibzfs_user_quota))
        args.num_quotas = len(given)
        self._done(self._lib.rlibzfs_set_user_quotas(self._zfs, args))
