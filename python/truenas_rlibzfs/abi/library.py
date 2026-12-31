# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""The functions."""

from __future__ import annotations

from ctypes import POINTER, c_bool, c_char_p, c_int, c_size_t, c_uint, c_uint64, c_void_p
from typing import TYPE_CHECKING, Any, Protocol

from . import base, error, events, key, pool, props, replication, resource, snapshot, vdev

if TYPE_CHECKING:
    from ctypes import _CData, _Pointer

__all__ = ["CALLS", "Library", "Ref"]

type Ref[T: _CData] = T | _Pointer[T] | None
"""What a function takes for a pointer."""


class Library(Protocol):
    """The functions of libtruenas_rlibzfs. One that returns an address returns text that the program frees, which
    `ctypes.string_at()` reads.
    """

    def rlibzfs_free(self, result: _Pointer[Any] | int | None, /) -> None:
        """Frees what a call returned, with all that it points to. NULL is ignored. It takes only a pointer that the
        header does not declare `const`. It ends the program for a listing's item, or for a pointer that it can tell is
        not from this library, as `free()` does for one that is not from `malloc()`.
        """

    def rlibzfs_open(self, args: Ref[base.rlibzfs_open_args], /) -> _Pointer[base.rlibzfs]:
        """Opens the ZFS module. It fails with `ENOTSUP` for a ZFS release other than 2.4, or a kernel before Linux
        6.18.
        """

    def rlibzfs_close(self, zfs: Ref[base.rlibzfs], /) -> None:
        """Closes the module. Listings and other results stay as they are and can be used and freed later. NULL is
        ignored.
        """

    def rlibzfs_version(self, zfs: Ref[base.rlibzfs], /) -> _Pointer[base.rlibzfs_module_version]:
        """The release of the loaded ZFS module, which belongs to the handle."""

    def rlibzfs_history_prefix(self, zfs: Ref[base.rlibzfs], /) -> bytes | None:
        """What goes in front of the lines that changes log, which belongs to the handle, or NULL when they log none."""

    def rlibzfs_supported_pool_features(self, zfs: Ref[base.rlibzfs], /) -> _Pointer[base.rlibzfs_pool_features]:
        """The pool features that the loaded module supports."""

    def rlibzfs_supported_properties(
        self, zfs: Ref[base.rlibzfs], of: base.PropertyClass | int, /
    ) -> _Pointer[base.rlibzfs_property_infos]:
        """The properties of a class that the loaded module supports."""

    def rlibzfs_property_descs(
        self, of: base.PropertyClass | int, count: Ref[c_size_t], /
    ) -> _Pointer[base.rlibzfs_prop_desc]:
        """Every property of a class, in ZFS's order. The array is not freed."""

    def rlibzfs_property_desc(self, of: base.PropertyClass | int, name: bytes, /) -> _Pointer[base.rlibzfs_prop_desc]:
        """The property of a class that has the name. It is not freed."""

    def rlibzfs_property_set_names(self, set: base.PropertySet | int, count: Ref[c_size_t], /) -> _Pointer[c_char_p]:
        """The names of the properties in a set, which go into `props` of a read's arguments and their number into
        `num_props`. The array is not freed.
        """

    def rlibzfs_features(self, count: Ref[c_size_t], /) -> _Pointer[base.rlibzfs_feature_desc]:
        """Every pool feature that the library knows, in ZFS's order. `rlibzfs_supported_pool_features()` tells which
        ones the loaded module has. The array is not freed.
        """

    def rlibzfs_type_name(self, kind: base.Type | int, /) -> bytes | None:
        """The name of a type, such as `filesystem`, or NULL for one that no resource or bookmark has. It is not freed.
        """

    def rlibzfs_check_pool_name(self, name: bytes, /) -> int:
        """Checks that a new pool could have the name. The error's text says which rule the name breaks."""

    def rlibzfs_check_resource_name(self, name: bytes, kind: base.Type | int, /) -> int:
        """Checks that a resource or bookmark of the type could have the name. The error's text says which rule the name
        breaks.
        """

    def rlibzfs_last_error(self, /) -> _Pointer[error.rlibzfs_error]:
        """What went wrong in the calling thread's last call that failed, which its next one that fails replaces. It is
        never NULL. Before any call has failed, its code is `Code.NONE`.
        """

    def rlibzfs_find_prop(self, props: Ref[props.rlibzfs_props], name: bytes, /) -> _Pointer[props.rlibzfs_prop]:
        """The property with the name, or NULL when the object has none or it was not asked for. NULL has no properties.
        """

    def rlibzfs_load_encryption_key(
        self, zfs: Ref[base.rlibzfs], args: Ref[key.rlibzfs_load_encryption_key_args], /
    ) -> int:
        """Loads the key of an encryption root, as `zfs load-key` does. It mounts nothing. A wrong key fails with
        `EACCES`.
        """

    def rlibzfs_check_encryption_key(
        self, zfs: Ref[base.rlibzfs], args: Ref[key.rlibzfs_load_encryption_key_args], is_key: Ref[c_bool], /
    ) -> int:
        """Whether a key is that of an encryption root, without loading it. What cannot be a key in the `keyformat` of
        the resource is not its key either.
        """

    def rlibzfs_unload_encryption_key(self, zfs: Ref[base.rlibzfs], resource: bytes, /) -> int:
        """Unloads the key of an encryption root, as `zfs unload-key` does. It fails with `EBUSY` while a resource that
        needs the key is mounted or open.
        """

    def rlibzfs_change_encryption_key(
        self, zfs: Ref[base.rlibzfs], args: Ref[key.rlibzfs_change_encryption_key_args], /
    ) -> int:
        """Changes the key of an encrypted resource, as `zfs change-key` does. The key that it has now has to be loaded.
        A resource that used the key of its parent becomes an encryption root.
        """

    def rlibzfs_inherit_encryption_key(self, zfs: Ref[base.rlibzfs], resource: bytes, /) -> int:
        """Makes an encryption root use the key of its parent, as `zfs change-key -i` does. Both keys have to be loaded.
        """

    def rlibzfs_create_resource(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_create_resource_args], /
    ) -> int:
        """Creates a filesystem or volume, as `zfs create` does. Nothing is shared. A new volume is busy until udev has
        made its device node.
        """

    def rlibzfs_clone_snapshot(self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_clone_snapshot_args], /) -> int:
        """Creates a filesystem or volume from a snapshot, as `zfs clone` does. It shares the encryption root of the
        snapshot.
        """

    def rlibzfs_promote_clone(self, zfs: Ref[base.rlibzfs], clone: bytes, /) -> int:
        """Promotes a clone, as `zfs promote` does. It takes over the snapshots of its origin up to the one that it was
        created from, and the origin becomes its clone.
        """

    def rlibzfs_set_resource_properties(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_set_resource_properties_args], /
    ) -> int:
        """Sets properties of a filesystem, volume or snapshot, as `zfs set` does. The kernel sets each on its own, so
        when `failures` lists some that it could not set, the others are set. The mounts of the filesystem follow, but
        nothing is shared again.
        """

    def rlibzfs_inherit_resource_property(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_inherit_resource_property_args], /
    ) -> int:
        """Clears a property that is set on a filesystem, volume or snapshot, as `zfs inherit` does. The mounts of the
        filesystem follow.
        """

    def rlibzfs_rename_resource(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_rename_resource_args], /
    ) -> int:
        """Renames a filesystem or volume with everything beneath it, as `zfs rename` does. What is mounted is unmounted
        first, and mounted again where it then belongs.
        """

    def rlibzfs_destroy_resource(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_destroy_resource_args], /
    ) -> int:
        """Destroys a filesystem or volume, as `zfs destroy` does. A recursive destroy goes on past what it cannot
        destroy, and then fails with `Code.RESOURCE_NOT_DESTROYED` and what is left in `failures`.
        """

    def rlibzfs_mount_resource(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_mount_resource_args],
        mounted: Ref[_Pointer[base.rlibzfs_names]], /
    ) -> int:
        """Mounts a filesystem or snapshot, as `zfs mount` does. What is mounted already is left as it is. `mounted`
        gets the names of what it mounted, in that order. When it fails, what it mounted before stays mounted.
        """

    def rlibzfs_unmount_resource(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_unmount_resource_args],
        unmounted: Ref[_Pointer[base.rlibzfs_names]], /
    ) -> int:
        """Unmounts a filesystem or snapshot in the mount namespace of the caller, as `zfs unmount` does. What is not
        mounted is left as it is. `unmounted` gets the names of what it unmounted, in that order. When it fails, what it
        unmounted before stays unmounted, unless what failed was unloading a key.
        """

    def rlibzfs_resource(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_resource_args], /
    ) -> _Pointer[resource.rlibzfs_resource]:
        """Reads one filesystem, volume or snapshot. A pool's name reads its root filesystem."""

    def rlibzfs_resource_exists(self, zfs: Ref[base.rlibzfs], name: bytes, exists: Ref[c_bool], /) -> int:
        """Whether a filesystem, volume or snapshot has the name."""

    def rlibzfs_walk_resources(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_walk_resources_args], /
    ) -> _Pointer[resource.rlibzfs_resources]:
        """Lists a resource and everything beneath it. After an item that failed it goes on with the rest."""

    def rlibzfs_child_resources(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_child_resources_args], /
    ) -> _Pointer[resource.rlibzfs_resources]:
        """Lists the filesystems and volumes directly beneath a resource, in no order. It ends after an item that
        failed.
        """

    def rlibzfs_root_filesystems(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_root_filesystems_args], /
    ) -> _Pointer[resource.rlibzfs_resources]:
        """Lists the root filesystem of each imported pool. After an item that failed it goes on with the rest."""

    def rlibzfs_resources_read(self, list: Ref[resource.rlibzfs_resources], /) -> _Pointer[resource.rlibzfs_resource]:
        """The next resource, which lasts until the next read or the close."""

    def rlibzfs_resources_close(self, list: Ref[resource.rlibzfs_resources], /) -> None:
        """Ends a listing. NULL is ignored."""

    def rlibzfs_user_quota_prefix(self, quota_type: resource.UserQuotaType | int, /) -> bytes | None:
        """What the property names of a figure start with, such as `userquota@`, which an ID follows, or NULL for a
        figure that is not listed. It is not freed.
        """

    def rlibzfs_user_space(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_user_space_args], /
    ) -> _Pointer[resource.rlibzfs_user_spaces]:
        """Lists one figure of every user, group or project that has it. A figure that needs a feature that the pool
        lacks has none. It ends after an item that failed.
        """

    def rlibzfs_user_spaces_read(
        self, list: Ref[resource.rlibzfs_user_spaces], /
    ) -> _Pointer[resource.rlibzfs_user_space]:
        """The next figure, which lasts until the next read or the close."""

    def rlibzfs_user_spaces_read_many(
        self, list: Ref[resource.rlibzfs_user_spaces], count: Ref[c_size_t], /
    ) -> _Pointer[resource.rlibzfs_user_space]:
        """The next figures as an array, and in `count` how many they are, which takes far fewer calls than reading them
        one by one. They last until the next read or the close. When reading fails after some figures, it returns those,
        and the next read fails.
        """

    def rlibzfs_user_spaces_close(self, list: Ref[resource.rlibzfs_user_spaces], /) -> None:
        """Ends a listing. NULL is ignored."""

    def rlibzfs_user_quota(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_user_quota_args], value: Ref[c_uint64], /
    ) -> int:
        """Reads one figure of one user, group or project, which is 0 for a limit that is not set. Users need no
        permission to read their own figures and those of their groups. A figure that needs a feature that the pool
        lacks fails with `ENOTSUP`.
        """

    def rlibzfs_set_user_quotas(
        self, zfs: Ref[base.rlibzfs], args: Ref[resource.rlibzfs_set_user_quotas_args], /
    ) -> int:
        """Sets what users, groups or projects may use of a filesystem. The kernel sets each limit on its own, so when
        `failures` lists some that it could not set, by a name such as `userquota@1000`, the others are set.
        """

    def rlibzfs_snapshots(
        self, zfs: Ref[base.rlibzfs], args: Ref[snapshot.rlibzfs_snapshots_args], /
    ) -> _Pointer[resource.rlibzfs_resources]:
        """Lists the snapshots of a filesystem or volume, but not those beneath it. It ends after an item that failed.
        """

    def rlibzfs_bookmarks(self, zfs: Ref[base.rlibzfs], resource: bytes, /) -> _Pointer[snapshot.rlibzfs_bookmarks]:
        """The bookmarks of a filesystem or volume, oldest first."""

    def rlibzfs_bookmark(self, zfs: Ref[base.rlibzfs], name: bytes, /) -> _Pointer[snapshot.rlibzfs_bookmark]:
        """One bookmark, by its full name."""

    def rlibzfs_snapshot_holds(self, zfs: Ref[base.rlibzfs], snapshot: bytes, /) -> _Pointer[snapshot.rlibzfs_holds]:
        """The holds of a snapshot."""

    def rlibzfs_space_written_since(
        self, zfs: Ref[base.rlibzfs], resource: bytes, since: bytes, space: Ref[snapshot.rlibzfs_space], /
    ) -> int:
        """The space written to a filesystem, volume or snapshot since an older snapshot or a bookmark of it."""

    def rlibzfs_space_freed_by_destroying(
        self, zfs: Ref[base.rlibzfs], first: bytes, last: bytes, space: Ref[snapshot.rlibzfs_space], /
    ) -> int:
        """The space that destroying the snapshots from the first to the last of one filesystem or volume would free."""

    def rlibzfs_create_snapshots(
        self, zfs: Ref[base.rlibzfs], args: Ref[snapshot.rlibzfs_create_snapshots_args],
        created: Ref[_Pointer[base.rlibzfs_names]], /
    ) -> int:
        """Takes snapshots, all of them or none, in one transaction group. `created` gets their full names."""

    def rlibzfs_destroy_snapshots(
        self, zfs: Ref[base.rlibzfs], args: Ref[snapshot.rlibzfs_destroy_snapshots_args], /
    ) -> int:
        """Destroys snapshots, all of them or none unless `independently` is set. One that does not exist is skipped."""

    def rlibzfs_hold_snapshots(
        self, zfs: Ref[base.rlibzfs], args: Ref[snapshot.rlibzfs_hold_snapshots_args],
        skipped: Ref[_Pointer[base.rlibzfs_names]], /
    ) -> int:
        """Holds snapshots, all of them or none, so that they cannot be destroyed until the holds are released. One that
        does not exist is skipped, and `skipped` gets its name.
        """

    def rlibzfs_hold_snapshots_temporarily(
        self, zfs: Ref[base.rlibzfs], args: Ref[snapshot.rlibzfs_hold_snapshots_args], /
    ) -> _Pointer[snapshot.rlibzfs_temporary_holds]:
        """Holds snapshots until the program frees the result or ends, all of them or none. It logs nothing."""

    def rlibzfs_release_holds(self, zfs: Ref[base.rlibzfs], args: Ref[snapshot.rlibzfs_release_holds_args], /) -> int:
        """Releases holds, all of them or none. It fails when a snapshot that is named does not have the tag, while in a
        tree or among all snapshots one without it is skipped. A snapshot whose destroy was deferred goes with its last
        hold.
        """

    def rlibzfs_rename_snapshot(
        self, zfs: Ref[base.rlibzfs], args: Ref[snapshot.rlibzfs_rename_snapshot_args], /
    ) -> int:
        """Renames a snapshot, as `zfs rename` does."""

    def rlibzfs_rollback_resource(
        self, zfs: Ref[base.rlibzfs], args: Ref[snapshot.rlibzfs_rollback_resource_args], /
    ) -> int:
        """Rolls a filesystem or volume back to a snapshot, as `zfs rollback` does. It fails with `EEXIST` when there
        are newer snapshots or bookmarks, unless they are to be destroyed.
        """

    def rlibzfs_health_name(self, health: vdev.Health | int, /) -> bytes | None:
        """The name of a health, such as `ONLINE`, or NULL for `Health.NONE`. It is not freed."""

    def rlibzfs_vdev_state_name(self, state: vdev.VdevState | int, /) -> bytes | None:
        """The name of a vdev's state, such as `CANT_OPEN`, or `ONLINE` for a healthy one as `zpool status` shows it. It
        is NULL for a state that is not listed, and it is not freed.
        """

    def rlibzfs_vdev_class_name(self, vdev_class: vdev.VdevClass | int, /) -> bytes | None:
        """The name of a class, such as `special`, or NULL for `VdevClass.NONE`. It is not freed."""

    def rlibzfs_vdev_properties(
        self, zfs: Ref[base.rlibzfs], args: Ref[vdev.rlibzfs_vdev_properties_args], /
    ) -> _Pointer[props.rlibzfs_props]:
        """Reads the properties of a vdev, as `zpool get all POOL VDEV` shows them."""

    def rlibzfs_read_vdev_label(self, device: int, /) -> _Pointer[vdev.rlibzfs_vdev_label]:
        """Reads the label of a device or file, which is open for reading. It returns NULL with `errno` 0 for one that
        is part of no pool, such as one that was detached. ZFS writes to a block device past the page cache, so open one
        with `O_DIRECT`.
        """

    def rlibzfs_clear_vdev_label(self, device: int, num_cleared: Ref[c_size_t], /) -> int:
        """Clears the labels of a device or file, which is open for reading and writing, as `zpool labelclear -f` does,
        so that no pool is found on it. `num_cleared` gets how many of its four labels it cleared. It leaves anything
        that is no label of ZFS as it is, but does not check whether a pool uses the device. Open a block device with
        `O_EXCL`, which fails for one of an imported pool, and with `O_DIRECT`, since ZFS writes to it past the page
        cache.
        """

    def rlibzfs_pool_status_name(self, status: pool.PoolStatus | int, /) -> bytes | None:
        """The name of a status in libzfs, such as `ZPOOL_STATUS_FEAT_DISABLED`, or NULL for one that is not listed. It
        is not freed.
        """

    def rlibzfs_scan_func_name(self, func: pool.ScanFunc | int, /) -> bytes | None:
        """The name of what a scan does, such as `SCRUB`, or NULL for a number that is not listed. It is not freed."""

    def rlibzfs_scan_state_name(self, state: pool.ScanState | int, /) -> bytes | None:
        """The name of how far a scan got, such as `FINISHED`, or NULL for a number that is not listed. It is not freed.
        """

    def rlibzfs_pool(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_pool_args], /) -> _Pointer[pool.rlibzfs_pool]:
        """Reads one imported pool. With nothing asked for it only looks the name up. It can block while the pool's I/O
        is suspended.
        """

    def rlibzfs_pool_exists(self, zfs: Ref[base.rlibzfs], name: bytes, exists: Ref[c_bool], /) -> int:
        """Whether an imported pool has the name, which one that is faulted or suspended has too."""

    def rlibzfs_pool_names(self, zfs: Ref[base.rlibzfs], /) -> _Pointer[base.rlibzfs_names]:
        """The names of the imported pools."""

    def rlibzfs_pools(
        self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_pools_args], /
    ) -> _Pointer[pool.rlibzfs_pools]:
        """Lists the imported pools. After an item that failed it goes on with the next pool."""

    def rlibzfs_pools_read(self, list: Ref[pool.rlibzfs_pools], /) -> _Pointer[pool.rlibzfs_pool]:
        """The next pool, which lasts until the next read or the close."""

    def rlibzfs_pools_close(self, list: Ref[pool.rlibzfs_pools], /) -> None:
        """Ends a listing. NULL is ignored."""

    def rlibzfs_create_pool(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_create_pool_args], /) -> int:
        """Creates a pool and its root dataset, as `zpool create` does. Nothing is shared."""

    def rlibzfs_destroy_pool(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_destroy_pool_args], /) -> int:
        """Destroys a pool, as `zpool destroy` does. It unmounts everything in the pool first. It fails with `EBUSY`
        while a resource of the pool is open, such as a volume.
        """

    def rlibzfs_importable_pools(
        self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_importable_pools_args], /
    ) -> _Pointer[pool.rlibzfs_importable_pools]:
        """Looks for the pools that could be imported, as `zpool import` does, and lists them. Reading a pool has the
        kernel try to load it, which writes nothing but can take seconds. After an item that failed the listing goes on
        with the next pool. It needs root.
        """

    def rlibzfs_importable_pools_read(
        self, list: Ref[pool.rlibzfs_importable_pools], /
    ) -> _Pointer[pool.rlibzfs_importable_pool]:
        """The next pool, which lasts until the next read or the close."""

    def rlibzfs_importable_pools_close(self, list: Ref[pool.rlibzfs_importable_pools], /) -> None:
        """Ends a listing. NULL is ignored."""

    def rlibzfs_import_pool(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_import_pool_args], /) -> int:
        """Imports a pool, as `zpool import -N` does. It mounts nothing and loads no key."""

    def rlibzfs_export_pool(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_export_pool_args], /) -> int:
        """Exports a pool, as `zpool export` does, so that any host can import it. It unmounts everything in the pool
        first, and unloads its keys. It fails with `EBUSY` while a resource of the pool is open, such as a volume.
        """

    def rlibzfs_set_pool_properties(
        self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_set_pool_properties_args], /
    ) -> int:
        """Sets properties of a pool and enables features, as `zpool set` does. All of them are set or none is, but a
        `cachefile` that is given with others is set after them.
        """

    def rlibzfs_online_device(
        self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_online_device_args], state: Ref[c_uint], /
    ) -> int:
        """Brings a device online, as `zpool online` does. `state` gets the state that it is in then, which is
        `VdevState.HEALTHY` unless the device is missing or damaged.
        """

    def rlibzfs_offline_device(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_offline_device_args], /) -> int:
        """Takes a device offline, as `zpool offline` does. It fails with `EBUSY` for one that the pool needs."""

    def rlibzfs_clear_pool_errors(
        self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_clear_pool_errors_args], /
    ) -> int:
        """Clears the error counts of a pool's devices, brings those back online that faulted for errors, and resumes a
        suspended pool, as `zpool clear` does.
        """

    def rlibzfs_scan_pool(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_scan_pool_args], /) -> int:
        """Starts or stops a scrub or resilver, as `zpool scrub` and `zpool resilver` do. What it starts goes on after
        the call returns. When another scan or a rebuild is in the way, the code of the error says which, such as
        `Code.POOL_SCRUBBING`.
        """

    def rlibzfs_trim_pool(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_trim_pool_args], /) -> int:
        """Starts, suspends or cancels the trims of a pool's devices, as `zpool trim` does. A trim that it starts goes
        on after the call returns. When `failures` lists devices, the others did as asked.
        """

    def rlibzfs_sync_pool(self, zfs: Ref[base.rlibzfs], pool: bytes, /) -> int:
        """Waits until a pool has written out what it holds in memory, as `zpool sync` does."""

    def rlibzfs_wait_for_activity(
        self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_wait_for_activity_args], waited: Ref[c_bool], /
    ) -> int:
        """Waits until an activity has ended, as `zpool wait` does. `waited` gets whether there was one to wait for. An
        export of the pool ends the wait too, but a signal does not.
        """

    def rlibzfs_prefetch_pool(self, zfs: Ref[base.rlibzfs], pool: bytes, /) -> int:
        """Reads the dedup table and the block reference table of a pool into the ARC, as `zpool prefetch` does."""

    def rlibzfs_prune_dedup_table(
        self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_prune_dedup_table_args], /
    ) -> int:
        """Removes unique entries from the dedup table of a pool, as `zpool ddtprune` does. Their blocks stay, but no
        new write is deduplicated against them.
        """

    def rlibzfs_upgrade_pool(
        self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_upgrade_pool_args],
        upgrade: Ref[_Pointer[pool.rlibzfs_pool_upgrade]], /
    ) -> int:
        """Enables every feature that the module supports and the `compatibility` property of the pool allows, as `zpool
        upgrade` does. `upgrade` gets what changed. When it fails part of the way, the features before that stay
        enabled.
        """

    def rlibzfs_add_vdevs(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_add_vdevs_args], /) -> int:
        """Adds vdevs to a pool, as `zpool add` does. A RAID-Z or dRAID vdev cannot be removed again."""

    def rlibzfs_attach_vdev(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_attach_vdev_args], /) -> int:
        """Attaches a device to a vdev, as `zpool attach` does. A device on its own becomes a mirror, and a mirror or
        RAID-Z grows by one device. Copying the data goes on after the call returns.
        """

    def rlibzfs_replace_vdev(self, zfs: Ref[base.rlibzfs], args: Ref[pool.rlibzfs_replace_vdev_args], /) -> int:
        """Replaces a device, as `zpool replace` does. Copying the data goes on after the call returns, and the old
        device goes once it is done.
        """

    def rlibzfs_detach_vdev(self, zfs: Ref[base.rlibzfs], pool: bytes, device: bytes, /) -> int:
        """Detaches a device from its mirror, or one that is being replaced or a hot spare in use from what holds it, as
        `zpool detach` does.
        """

    def rlibzfs_remove_vdev(self, zfs: Ref[base.rlibzfs], pool: bytes, device: bytes, /) -> int:
        """Removes a top-level vdev, a cache device or a hot spare that is not in use, as `zpool remove` does. The data
        of a top-level vdev is copied to the others first, which goes on after the call returns.
        """

    def rlibzfs_cancel_vdev_removal(self, zfs: Ref[base.rlibzfs], pool: bytes, /) -> int:
        """Stops the removal of a top-level vdev, which stays in the pool, as `zpool remove -s` does."""

    def rlibzfs_events(self, zfs: Ref[base.rlibzfs], /) -> _Pointer[events.rlibzfs_events]:
        """Lists the kernel's events, from the oldest that it keeps. After an item that failed with `EINTR` it goes on,
        and after any other it ends.
        """

    def rlibzfs_events_read(self, list: Ref[events.rlibzfs_events], /) -> _Pointer[events.rlibzfs_event]:
        """The next event, which lasts until the next read or the close. At the newest event the listing ends, or waits
        for the next one when it blocks.
        """

    def rlibzfs_events_set_blocking(self, list: Ref[events.rlibzfs_events], blocking: bool, /) -> int:
        """Makes `rlibzfs_events_read()` wait for the next event rather than end at the newest, or the other way round.
        A signal ends the wait with `EINTR`.
        """

    def rlibzfs_events_seek(self, list: Ref[events.rlibzfs_events], eid: int, /) -> int:
        """Goes on after the event with the number, or from `RLIBZFS_EVENTS_START` or `RLIBZFS_EVENTS_END`. It fails
        with `ENOENT` for an event that the kernel does not keep.
        """

    def rlibzfs_events_close(self, list: Ref[events.rlibzfs_events], /) -> None:
        """Ends a listing. NULL is ignored."""

    def rlibzfs_pool_history(
        self, zfs: Ref[base.rlibzfs], args: Ref[events.rlibzfs_pool_history_args], /
    ) -> _Pointer[events.rlibzfs_history]:
        """Lists the history of a pool, oldest first. A pool keeps the records of its creation and the latest. It ends
        after an item that failed.
        """

    def rlibzfs_history_read(self, list: Ref[events.rlibzfs_history], /) -> _Pointer[events.rlibzfs_history_record]:
        """The next record, which lasts until the next read or the close."""

    def rlibzfs_history_offset(self, list: Ref[events.rlibzfs_history], offset: Ref[c_uint64], /) -> int:
        """Where the record that comes next starts, for the `offset` of a later listing."""

    def rlibzfs_history_close(self, list: Ref[events.rlibzfs_history], /) -> None:
        """Ends a listing. NULL is ignored."""

    def rlibzfs_error_log(self, zfs: Ref[base.rlibzfs], pool: bytes, /) -> _Pointer[events.rlibzfs_error_entries]:
        """The objects in a pool's error log, each once and in order."""

    def rlibzfs_error_entry_path(
        self, zfs: Ref[base.rlibzfs], pool: bytes, entry: Ref[events.rlibzfs_error_entry], /
    ) -> int | None:
        """The name that `zpool status -v` shows for an object in a pool's error log: the file's path when its
        filesystem is mounted, and otherwise the resource's name with the path or the numbers.
        """

    def rlibzfs_resource_name_by_id(self, zfs: Ref[base.rlibzfs], pool: bytes, objset: int, /) -> int | None:
        """The name of the resource of a pool that has the objset number."""

    def rlibzfs_object_path(self, zfs: Ref[base.rlibzfs], resource: bytes, object: int, /) -> int | None:
        """The path of a file from the root of its filesystem, by its object number."""

    def rlibzfs_new_send_progress(self, /) -> _Pointer[replication.rlibzfs_send_progress]:
        """Makes the progress of a send, which only one send at a time can use. The program frees it with
        `rlibzfs_free()` once the send has returned and no thread reads it any more.
        """

    def rlibzfs_send_status(
        self, zfs: Ref[base.rlibzfs], progress: Ref[replication.rlibzfs_send_progress], /
    ) -> _Pointer[replication.rlibzfs_send_status]:
        """Reads how far a send has got. It returns NULL with `errno` 0 while the send writes no stream. Only the
        process that sends can read it.
        """

    def rlibzfs_send(self, zfs: Ref[base.rlibzfs], args: Ref[replication.rlibzfs_send_args], /) -> int:
        """Writes a stream, as `zfs send` does. It returns once all of it is written. The kernel sends `SIGPIPE` to the
        calling thread when the reader of a pipe goes away, which ends a program that neither ignores nor blocks it.
        """

    def rlibzfs_estimate_send_size(
        self, zfs: Ref[base.rlibzfs], stream: Ref[replication.rlibzfs_send_stream], size: Ref[c_uint64], /
    ) -> int:
        """The size in bytes that the kernel expects a stream to have, as `zfs send -nv` prints it."""

    def rlibzfs_resume_send(self, zfs: Ref[base.rlibzfs], args: Ref[replication.rlibzfs_resume_send_args], /) -> int:
        """Writes the rest of a stream that a resumable receive broke off, as `zfs send -t` does."""

    def rlibzfs_decode_resume_token(self, token: bytes, /) -> _Pointer[replication.rlibzfs_resume_token]:
        """Decodes a `receive_resume_token`, as `zfs send -nvt` does."""

    def rlibzfs_receive(
        self, zfs: Ref[base.rlibzfs], args: Ref[replication.rlibzfs_receive_args],
        summary: Ref[_Pointer[replication.rlibzfs_receive_summary]], /
    ) -> int:
        """Receives a stream, as `zfs receive` does. `summary` gets what it received. When it fails, the snapshots of
        the stream before the one that failed stay received.
        """

    def rlibzfs_abort_resumable_receive(self, zfs: Ref[base.rlibzfs], resource: bytes, /) -> int:
        """Discards what a resumable receive kept when it broke off, as `zfs receive -A` does. That is the filesystem or
        volume itself if the receive made it.
        """

    def rlibzfs_new_replication_cancel(self, /) -> _Pointer[replication.rlibzfs_replication_cancel]:
        """Makes a way to stop local replications. The program frees it with `rlibzfs_free()` once they have returned
        and no thread uses it any more.
        """

    def rlibzfs_cancel_replication(self, cancel: Ref[replication.rlibzfs_replication_cancel], /) -> int:
        """Stops the local replications that were given `cancel`, and any that are given it later. One whose stream had
        not all been moved fails with `Code.REPLICATION_CANCELLED`.
        """

    def rlibzfs_local_replicate(
        self, zfs: Ref[base.rlibzfs], args: Ref[replication.rlibzfs_local_replicate_args],
        summary: Ref[_Pointer[replication.rlibzfs_receive_summary]], /
    ) -> int:
        """Sends a stream and receives it on this host, as `zfs send | zfs receive` does. `summary` gets what it
        received.
        """


CALLS: dict[str, tuple[Any, list[Any]]] = {
    "rlibzfs_free": (None, [c_void_p]),
    "rlibzfs_open": (POINTER(base.rlibzfs), [POINTER(base.rlibzfs_open_args)]),
    "rlibzfs_close": (None, [POINTER(base.rlibzfs)]),
    "rlibzfs_version": (POINTER(base.rlibzfs_module_version), [POINTER(base.rlibzfs)]),
    "rlibzfs_history_prefix": (c_char_p, [POINTER(base.rlibzfs)]),
    "rlibzfs_supported_pool_features": (POINTER(base.rlibzfs_pool_features), [POINTER(base.rlibzfs)]),
    "rlibzfs_supported_properties": (POINTER(base.rlibzfs_property_infos), [POINTER(base.rlibzfs), c_uint]),
    "rlibzfs_property_descs": (POINTER(base.rlibzfs_prop_desc), [c_uint, POINTER(c_size_t)]),
    "rlibzfs_property_desc": (POINTER(base.rlibzfs_prop_desc), [c_uint, c_char_p]),
    "rlibzfs_property_set_names": (POINTER(c_char_p), [c_uint, POINTER(c_size_t)]),
    "rlibzfs_features": (POINTER(base.rlibzfs_feature_desc), [POINTER(c_size_t)]),
    "rlibzfs_type_name": (c_char_p, [c_uint]),
    "rlibzfs_check_pool_name": (c_int, [c_char_p]),
    "rlibzfs_check_resource_name": (c_int, [c_char_p, c_uint]),
    "rlibzfs_last_error": (POINTER(error.rlibzfs_error), []),
    "rlibzfs_find_prop": (POINTER(props.rlibzfs_prop), [POINTER(props.rlibzfs_props), c_char_p]),
    "rlibzfs_load_encryption_key": (c_int, [POINTER(base.rlibzfs), POINTER(key.rlibzfs_load_encryption_key_args)]),
    "rlibzfs_check_encryption_key": (c_int, [POINTER(base.rlibzfs), POINTER(key.rlibzfs_load_encryption_key_args),
        POINTER(c_bool)]),
    "rlibzfs_unload_encryption_key": (c_int, [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_change_encryption_key": (c_int, [POINTER(base.rlibzfs),
        POINTER(key.rlibzfs_change_encryption_key_args)]),
    "rlibzfs_inherit_encryption_key": (c_int, [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_create_resource": (c_int, [POINTER(base.rlibzfs), POINTER(resource.rlibzfs_create_resource_args)]),
    "rlibzfs_clone_snapshot": (c_int, [POINTER(base.rlibzfs), POINTER(resource.rlibzfs_clone_snapshot_args)]),
    "rlibzfs_promote_clone": (c_int, [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_set_resource_properties": (c_int, [POINTER(base.rlibzfs),
        POINTER(resource.rlibzfs_set_resource_properties_args)]),
    "rlibzfs_inherit_resource_property": (c_int, [POINTER(base.rlibzfs),
        POINTER(resource.rlibzfs_inherit_resource_property_args)]),
    "rlibzfs_rename_resource": (c_int, [POINTER(base.rlibzfs), POINTER(resource.rlibzfs_rename_resource_args)]),
    "rlibzfs_destroy_resource": (c_int, [POINTER(base.rlibzfs), POINTER(resource.rlibzfs_destroy_resource_args)]),
    "rlibzfs_mount_resource": (c_int, [POINTER(base.rlibzfs), POINTER(resource.rlibzfs_mount_resource_args),
        POINTER(POINTER(base.rlibzfs_names))]),
    "rlibzfs_unmount_resource": (c_int, [POINTER(base.rlibzfs), POINTER(resource.rlibzfs_unmount_resource_args),
        POINTER(POINTER(base.rlibzfs_names))]),
    "rlibzfs_resource": (POINTER(resource.rlibzfs_resource), [POINTER(base.rlibzfs),
        POINTER(resource.rlibzfs_resource_args)]),
    "rlibzfs_resource_exists": (c_int, [POINTER(base.rlibzfs), c_char_p, POINTER(c_bool)]),
    "rlibzfs_walk_resources": (POINTER(resource.rlibzfs_resources), [POINTER(base.rlibzfs),
        POINTER(resource.rlibzfs_walk_resources_args)]),
    "rlibzfs_child_resources": (POINTER(resource.rlibzfs_resources), [POINTER(base.rlibzfs),
        POINTER(resource.rlibzfs_child_resources_args)]),
    "rlibzfs_root_filesystems": (POINTER(resource.rlibzfs_resources), [POINTER(base.rlibzfs),
        POINTER(resource.rlibzfs_root_filesystems_args)]),
    "rlibzfs_resources_read": (POINTER(resource.rlibzfs_resource), [POINTER(resource.rlibzfs_resources)]),
    "rlibzfs_resources_close": (None, [POINTER(resource.rlibzfs_resources)]),
    "rlibzfs_user_quota_prefix": (c_char_p, [c_uint]),
    "rlibzfs_user_space": (POINTER(resource.rlibzfs_user_spaces), [POINTER(base.rlibzfs),
        POINTER(resource.rlibzfs_user_space_args)]),
    "rlibzfs_user_spaces_read": (POINTER(resource.rlibzfs_user_space), [POINTER(resource.rlibzfs_user_spaces)]),
    "rlibzfs_user_spaces_read_many": (POINTER(resource.rlibzfs_user_space), [POINTER(resource.rlibzfs_user_spaces),
        POINTER(c_size_t)]),
    "rlibzfs_user_spaces_close": (None, [POINTER(resource.rlibzfs_user_spaces)]),
    "rlibzfs_user_quota": (c_int, [POINTER(base.rlibzfs), POINTER(resource.rlibzfs_user_quota_args),
        POINTER(c_uint64)]),
    "rlibzfs_set_user_quotas": (c_int, [POINTER(base.rlibzfs), POINTER(resource.rlibzfs_set_user_quotas_args)]),
    "rlibzfs_snapshots": (POINTER(resource.rlibzfs_resources), [POINTER(base.rlibzfs),
        POINTER(snapshot.rlibzfs_snapshots_args)]),
    "rlibzfs_bookmarks": (POINTER(snapshot.rlibzfs_bookmarks), [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_bookmark": (POINTER(snapshot.rlibzfs_bookmark), [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_snapshot_holds": (POINTER(snapshot.rlibzfs_holds), [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_space_written_since": (c_int, [POINTER(base.rlibzfs), c_char_p, c_char_p,
        POINTER(snapshot.rlibzfs_space)]),
    "rlibzfs_space_freed_by_destroying": (c_int, [POINTER(base.rlibzfs), c_char_p, c_char_p,
        POINTER(snapshot.rlibzfs_space)]),
    "rlibzfs_create_snapshots": (c_int, [POINTER(base.rlibzfs), POINTER(snapshot.rlibzfs_create_snapshots_args),
        POINTER(POINTER(base.rlibzfs_names))]),
    "rlibzfs_destroy_snapshots": (c_int, [POINTER(base.rlibzfs), POINTER(snapshot.rlibzfs_destroy_snapshots_args)]),
    "rlibzfs_hold_snapshots": (c_int, [POINTER(base.rlibzfs), POINTER(snapshot.rlibzfs_hold_snapshots_args),
        POINTER(POINTER(base.rlibzfs_names))]),
    "rlibzfs_hold_snapshots_temporarily": (POINTER(snapshot.rlibzfs_temporary_holds), [POINTER(base.rlibzfs),
        POINTER(snapshot.rlibzfs_hold_snapshots_args)]),
    "rlibzfs_release_holds": (c_int, [POINTER(base.rlibzfs), POINTER(snapshot.rlibzfs_release_holds_args)]),
    "rlibzfs_rename_snapshot": (c_int, [POINTER(base.rlibzfs), POINTER(snapshot.rlibzfs_rename_snapshot_args)]),
    "rlibzfs_rollback_resource": (c_int, [POINTER(base.rlibzfs), POINTER(snapshot.rlibzfs_rollback_resource_args)]),
    "rlibzfs_health_name": (c_char_p, [c_uint]),
    "rlibzfs_vdev_state_name": (c_char_p, [c_uint]),
    "rlibzfs_vdev_class_name": (c_char_p, [c_uint]),
    "rlibzfs_vdev_properties": (POINTER(props.rlibzfs_props), [POINTER(base.rlibzfs),
        POINTER(vdev.rlibzfs_vdev_properties_args)]),
    "rlibzfs_read_vdev_label": (POINTER(vdev.rlibzfs_vdev_label), [c_int]),
    "rlibzfs_clear_vdev_label": (c_int, [c_int, POINTER(c_size_t)]),
    "rlibzfs_pool_status_name": (c_char_p, [c_uint]),
    "rlibzfs_scan_func_name": (c_char_p, [c_uint]),
    "rlibzfs_scan_state_name": (c_char_p, [c_uint]),
    "rlibzfs_pool": (POINTER(pool.rlibzfs_pool), [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_pool_args)]),
    "rlibzfs_pool_exists": (c_int, [POINTER(base.rlibzfs), c_char_p, POINTER(c_bool)]),
    "rlibzfs_pool_names": (POINTER(base.rlibzfs_names), [POINTER(base.rlibzfs)]),
    "rlibzfs_pools": (POINTER(pool.rlibzfs_pools), [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_pools_args)]),
    "rlibzfs_pools_read": (POINTER(pool.rlibzfs_pool), [POINTER(pool.rlibzfs_pools)]),
    "rlibzfs_pools_close": (None, [POINTER(pool.rlibzfs_pools)]),
    "rlibzfs_create_pool": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_create_pool_args)]),
    "rlibzfs_destroy_pool": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_destroy_pool_args)]),
    "rlibzfs_importable_pools": (POINTER(pool.rlibzfs_importable_pools), [POINTER(base.rlibzfs),
        POINTER(pool.rlibzfs_importable_pools_args)]),
    "rlibzfs_importable_pools_read": (POINTER(pool.rlibzfs_importable_pool),
        [POINTER(pool.rlibzfs_importable_pools)]),
    "rlibzfs_importable_pools_close": (None, [POINTER(pool.rlibzfs_importable_pools)]),
    "rlibzfs_import_pool": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_import_pool_args)]),
    "rlibzfs_export_pool": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_export_pool_args)]),
    "rlibzfs_set_pool_properties": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_set_pool_properties_args)]),
    "rlibzfs_online_device": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_online_device_args),
        POINTER(c_uint)]),
    "rlibzfs_offline_device": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_offline_device_args)]),
    "rlibzfs_clear_pool_errors": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_clear_pool_errors_args)]),
    "rlibzfs_scan_pool": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_scan_pool_args)]),
    "rlibzfs_trim_pool": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_trim_pool_args)]),
    "rlibzfs_sync_pool": (c_int, [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_wait_for_activity": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_wait_for_activity_args),
        POINTER(c_bool)]),
    "rlibzfs_prefetch_pool": (c_int, [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_prune_dedup_table": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_prune_dedup_table_args)]),
    "rlibzfs_upgrade_pool": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_upgrade_pool_args),
        POINTER(POINTER(pool.rlibzfs_pool_upgrade))]),
    "rlibzfs_add_vdevs": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_add_vdevs_args)]),
    "rlibzfs_attach_vdev": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_attach_vdev_args)]),
    "rlibzfs_replace_vdev": (c_int, [POINTER(base.rlibzfs), POINTER(pool.rlibzfs_replace_vdev_args)]),
    "rlibzfs_detach_vdev": (c_int, [POINTER(base.rlibzfs), c_char_p, c_char_p]),
    "rlibzfs_remove_vdev": (c_int, [POINTER(base.rlibzfs), c_char_p, c_char_p]),
    "rlibzfs_cancel_vdev_removal": (c_int, [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_events": (POINTER(events.rlibzfs_events), [POINTER(base.rlibzfs)]),
    "rlibzfs_events_read": (POINTER(events.rlibzfs_event), [POINTER(events.rlibzfs_events)]),
    "rlibzfs_events_set_blocking": (c_int, [POINTER(events.rlibzfs_events), c_bool]),
    "rlibzfs_events_seek": (c_int, [POINTER(events.rlibzfs_events), c_uint64]),
    "rlibzfs_events_close": (None, [POINTER(events.rlibzfs_events)]),
    "rlibzfs_pool_history": (POINTER(events.rlibzfs_history), [POINTER(base.rlibzfs),
        POINTER(events.rlibzfs_pool_history_args)]),
    "rlibzfs_history_read": (POINTER(events.rlibzfs_history_record), [POINTER(events.rlibzfs_history)]),
    "rlibzfs_history_offset": (c_int, [POINTER(events.rlibzfs_history), POINTER(c_uint64)]),
    "rlibzfs_history_close": (None, [POINTER(events.rlibzfs_history)]),
    "rlibzfs_error_log": (POINTER(events.rlibzfs_error_entries), [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_error_entry_path": (c_void_p, [POINTER(base.rlibzfs), c_char_p, POINTER(events.rlibzfs_error_entry)]),
    "rlibzfs_resource_name_by_id": (c_void_p, [POINTER(base.rlibzfs), c_char_p, c_uint64]),
    "rlibzfs_object_path": (c_void_p, [POINTER(base.rlibzfs), c_char_p, c_uint64]),
    "rlibzfs_new_send_progress": (POINTER(replication.rlibzfs_send_progress), []),
    "rlibzfs_send_status": (POINTER(replication.rlibzfs_send_status), [POINTER(base.rlibzfs),
        POINTER(replication.rlibzfs_send_progress)]),
    "rlibzfs_send": (c_int, [POINTER(base.rlibzfs), POINTER(replication.rlibzfs_send_args)]),
    "rlibzfs_estimate_send_size": (c_int, [POINTER(base.rlibzfs), POINTER(replication.rlibzfs_send_stream),
        POINTER(c_uint64)]),
    "rlibzfs_resume_send": (c_int, [POINTER(base.rlibzfs), POINTER(replication.rlibzfs_resume_send_args)]),
    "rlibzfs_decode_resume_token": (POINTER(replication.rlibzfs_resume_token), [c_char_p]),
    "rlibzfs_receive": (c_int, [POINTER(base.rlibzfs), POINTER(replication.rlibzfs_receive_args),
        POINTER(POINTER(replication.rlibzfs_receive_summary))]),
    "rlibzfs_abort_resumable_receive": (c_int, [POINTER(base.rlibzfs), c_char_p]),
    "rlibzfs_new_replication_cancel": (POINTER(replication.rlibzfs_replication_cancel), []),
    "rlibzfs_cancel_replication": (c_int, [POINTER(replication.rlibzfs_replication_cancel)]),
    "rlibzfs_local_replicate": (c_int, [POINTER(base.rlibzfs), POINTER(replication.rlibzfs_local_replicate_args),
        POINTER(POINTER(replication.rlibzfs_receive_summary))]),
}
"""The type of what each function returns, and those of its arguments."""
