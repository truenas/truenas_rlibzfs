# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""Snapshots, bookmarks and holds."""

from __future__ import annotations

from ctypes import POINTER, Structure, c_bool, c_char_p, c_size_t, c_uint, c_uint32, c_uint64
from enum import IntEnum
from typing import TYPE_CHECKING

from .props import rlibzfs_new_prop

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["SnapshotOrder", "SnapshotSelect", "rlibzfs_snapshots_args", "rlibzfs_bookmark", "rlibzfs_bookmarks",
    "rlibzfs_hold", "rlibzfs_holds", "rlibzfs_space", "rlibzfs_snapshot_selection", "rlibzfs_create_snapshots_args",
    "rlibzfs_destroy_snapshots_args", "rlibzfs_hold_snapshots_args", "rlibzfs_temporary_holds",
    "rlibzfs_release_holds_args", "rlibzfs_rename_snapshot_args", "rlibzfs_rollback_resource_args"]


class SnapshotOrder(IntEnum):
    """The order that `rlibzfs_snapshots()` lists snapshots in."""

    UNSORTED = 0
    """The kernel's, which does not follow the names or when the snapshots were made. Each comes as soon as it is read.
    """
    CREATE_TXG = 1
    """Oldest first. The whole list is read before the first one comes."""


class SnapshotSelect(IntEnum):
    """How the snapshots of a call are picked."""

    NAMED = 0
    """Each by its full name, in `names`."""
    TREE = 1
    """Those with the one `name` of `resource` and of each filesystem and volume beneath it, as `zfs snapshot -r` and
    `zfs destroy -r` pick them.
    """
    ALL = 2
    """Every snapshot that `resource` has."""


class rlibzfs_snapshots_args(Structure):
    """What `rlibzfs_snapshots()` lists."""

    resource: bytes
    """The filesystem or volume whose snapshots are listed. It has to be given."""
    props: _Pointer[c_char_p]
    """The names of the properties to read of each, as for `rlibzfs_resource()`."""
    num_props: int
    """How many there are."""
    all_props: bool
    """Reads every property, whatever `props` names."""
    want: int
    """What else to read of each, as `RLIBZFS_RESOURCE_*` added up."""
    min_txg: int
    """The first transaction group whose snapshots are listed, or 0."""
    max_txg: int
    """The last transaction group whose snapshots are listed, or 0 for no last one."""
    order: int  # SnapshotOrder
    """The order."""


class rlibzfs_bookmark(Structure):
    """What a filesystem's or volume's snapshot was, kept after the snapshot's data is gone, so that an incremental send
    can start from it.
    """

    name: bytes
    """The full name, `RESOURCE#BOOKMARK`."""
    guid: int
    """The GUID of the snapshot."""
    createtxg: int
    """The transaction group that the snapshot was created in."""
    creation: int
    """When the snapshot was created, in seconds since the epoch."""
    ivset_guid: int
    """The GUID of the snapshot's IV set, or 0 when it is not encrypted."""
    referenced: int
    """The space that the snapshot referenced, or `RLIBZFS_NONE` when the bookmark does not record it."""
    logical_referenced: int
    """The logical space that the snapshot referenced, or `RLIBZFS_NONE`."""
    compress_ratio: int
    """The compression ratio of the snapshot in hundredths, or `RLIBZFS_NONE`."""
    redact_snaps: _Pointer[c_uint64]
    """The GUIDs of the snapshots that a redaction bookmark redacts with, or NULL for any other bookmark. Only
    `rlibzfs_bookmarks()` reads them.
    """
    num_redact_snaps: int
    """How many there are."""
    redact_complete: int  # Tristate
    """Whether the redaction of a redaction bookmark finished. Only `rlibzfs_bookmarks()` reads it."""


class rlibzfs_bookmarks(Structure):
    """Bookmarks."""

    items: _Pointer[rlibzfs_bookmark]
    """The bookmarks."""
    count: int
    """How many there are."""


class rlibzfs_hold(Structure):
    """A hold, which keeps a snapshot from being destroyed."""

    tag: bytes
    """The tag."""
    time: int
    """When it was placed, in seconds since the epoch."""


class rlibzfs_holds(Structure):
    """The holds of a snapshot."""

    items: _Pointer[rlibzfs_hold]
    """The holds, in the order of their tags."""
    count: int
    """How many there are."""


class rlibzfs_space(Structure):
    """Space, in bytes."""

    used: int
    """The space allocated, as `used` and `written` count it."""
    compressed: int
    """The size of the data after compression."""
    uncompressed: int
    """The size of the data before compression."""


class rlibzfs_snapshot_selection(Structure):
    """The snapshots that a call acts on. A field that belongs to another choice of `select` has to be zero."""

    select: int  # SnapshotSelect
    """How they are picked."""
    names: _Pointer[c_char_p]
    """For `SnapshotSelect.NAMED`, their full names, all in one pool."""
    num_names: int
    """How many there are."""
    resource: bytes
    """For the other two, the filesystem or volume. It then has to be given."""
    name: bytes
    """For `SnapshotSelect.TREE`, what follows the `@` in the name of each. It then has to be given."""
    exclude: _Pointer[c_char_p]
    """For `SnapshotSelect.TREE`, filesystems and volumes to leave out with everything beneath them."""
    num_exclude: int
    """How many there are."""
    recursive: bool
    """For `SnapshotSelect.ALL`, adds the snapshots of everything beneath `resource`."""


class rlibzfs_create_snapshots_args(Structure):
    """What `rlibzfs_create_snapshots()` takes."""

    snapshots: rlibzfs_snapshot_selection
    """The new snapshots, named or in a tree."""
    user_props: _Pointer[rlibzfs_new_prop]
    """User properties to set on each, with their values in `text`."""
    num_user_props: int
    """How many there are."""


class rlibzfs_destroy_snapshots_args(Structure):
    """What `rlibzfs_destroy_snapshots()` destroys."""

    snapshots: rlibzfs_snapshot_selection
    """The snapshots."""
    defer: bool
    """Marks a snapshot that has holds or clones, so that it is destroyed once the last of them goes, rather than
    failing for it.
    """
    release_holds: bool
    """Releases their holds first. The holds stay released when the destroy then fails."""
    clones: bool
    """Destroys their clones first, wherever they are, with everything beneath them, which needs root."""
    unmount: bool
    """Unmounts the snapshots and clones first, wherever they are mounted. Without it a mounted clone fails the whole
    call with `Code.RESOURCE_MOUNTED`, and a snapshot fails with `EBUSY` while it is mounted anywhere but in
    `.zfs/snapshot`.
    """
    independently: bool
    """Destroys each on its own, which needs root, so that those that cannot be destroyed do not keep the others."""


class rlibzfs_hold_snapshots_args(Structure):
    """What `rlibzfs_hold_snapshots()` and `rlibzfs_hold_snapshots_temporarily()` hold."""

    snapshots: rlibzfs_snapshot_selection
    """The snapshots."""
    tag: bytes
    """The tag of each hold, which a snapshot can have once. It is shorter than 256 bytes, and that of a temporary hold
    shorter than 239. It has to be given.
    """


class rlibzfs_temporary_holds(Structure):
    """Holds that `rlibzfs_free()` releases, as the end of the program does."""

    skipped: _Pointer[c_char_p]
    """The names of the snapshots that are not held because they do not exist."""
    num_skipped: int
    """How many there are."""


class rlibzfs_release_holds_args(Structure):
    """What `rlibzfs_release_holds()` releases."""

    snapshots: rlibzfs_snapshot_selection
    """The snapshots."""
    tag: bytes | None
    """The tag of the holds, or NULL for every hold that they have."""


class rlibzfs_rename_snapshot_args(Structure):
    """What `rlibzfs_rename_snapshot()` renames."""

    snapshot: bytes
    """The snapshot. It has to be given."""
    to: bytes
    """Its new full name, of the same filesystem or volume. It has to be given."""
    recursive: bool
    """Renames the snapshot of the same name of everything beneath the filesystem or volume too."""
    no_unmount: bool
    """Leaves the snapshot mounted beneath `.zfs/snapshot`."""


class rlibzfs_rollback_resource_args(Structure):
    """What `rlibzfs_rollback_resource()` rolls back."""

    snapshot: bytes
    """The snapshot to roll its filesystem or volume back to. It has to be given."""
    destroy_newer: bool
    """Destroys the snapshots and bookmarks that are newer than it first. They stay destroyed when the rollback then
    fails.
    """
    destroy_clones: bool
    """Destroys the clones of the newer snapshots too, with everything beneath them, which needs root. It implies
    `destroy_newer`.
    """
    unmount: bool
    """Unmounts the snapshots and clones that it destroys first, wherever they are mounted. Without it a mounted clone
    fails the call with `Code.RESOURCE_MOUNTED`, and a newer snapshot fails it with `EBUSY` while it is mounted anywhere
    but in `.zfs/snapshot`.
    """


rlibzfs_snapshots_args._fields_ = [("resource", c_char_p), ("props", POINTER(c_char_p)), ("num_props", c_size_t),
    ("all_props", c_bool), ("want", c_uint32), ("min_txg", c_uint64), ("max_txg", c_uint64), ("order", c_uint)]
rlibzfs_bookmark._fields_ = [("name", c_char_p), ("guid", c_uint64), ("createtxg", c_uint64),
    ("creation", c_uint64), ("ivset_guid", c_uint64), ("referenced", c_uint64), ("logical_referenced", c_uint64),
    ("compress_ratio", c_uint64), ("redact_snaps", POINTER(c_uint64)), ("num_redact_snaps", c_size_t),
    ("redact_complete", c_uint)]
rlibzfs_bookmarks._fields_ = [("items", POINTER(rlibzfs_bookmark)), ("count", c_size_t)]
rlibzfs_hold._fields_ = [("tag", c_char_p), ("time", c_uint64)]
rlibzfs_holds._fields_ = [("items", POINTER(rlibzfs_hold)), ("count", c_size_t)]
rlibzfs_space._fields_ = [("used", c_uint64), ("compressed", c_uint64), ("uncompressed", c_uint64)]
rlibzfs_snapshot_selection._fields_ = [("select", c_uint), ("names", POINTER(c_char_p)), ("num_names", c_size_t),
    ("resource", c_char_p), ("name", c_char_p), ("exclude", POINTER(c_char_p)), ("num_exclude", c_size_t),
    ("recursive", c_bool)]
rlibzfs_create_snapshots_args._fields_ = [("snapshots", rlibzfs_snapshot_selection),
    ("user_props", POINTER(rlibzfs_new_prop)), ("num_user_props", c_size_t)]
rlibzfs_destroy_snapshots_args._fields_ = [("snapshots", rlibzfs_snapshot_selection), ("defer", c_bool),
    ("release_holds", c_bool), ("clones", c_bool), ("unmount", c_bool), ("independently", c_bool)]
rlibzfs_hold_snapshots_args._fields_ = [("snapshots", rlibzfs_snapshot_selection), ("tag", c_char_p)]
rlibzfs_temporary_holds._fields_ = [("skipped", POINTER(c_char_p)), ("num_skipped", c_size_t)]
rlibzfs_release_holds_args._fields_ = [("snapshots", rlibzfs_snapshot_selection), ("tag", c_char_p)]
rlibzfs_rename_snapshot_args._fields_ = [("snapshot", c_char_p), ("to", c_char_p), ("recursive", c_bool),
    ("no_unmount", c_bool)]
rlibzfs_rollback_resource_args._fields_ = [("snapshot", c_char_p), ("destroy_newer", c_bool),
    ("destroy_clones", c_bool), ("unmount", c_bool)]
