# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""Events, the history and the error log of pools."""

from __future__ import annotations

from ctypes import POINTER, Structure, c_bool, c_char_p, c_int64, c_size_t, c_uint, c_uint64
from typing import TYPE_CHECKING

from .base import rlibzfs_nvlist

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["RLIBZFS_EVENTS_START", "RLIBZFS_EVENTS_END", "rlibzfs_events", "rlibzfs_history",
    "rlibzfs_history_record", "rlibzfs_event", "rlibzfs_pool_history_args", "rlibzfs_error_entry",
    "rlibzfs_error_entries"]

RLIBZFS_EVENTS_START = 0
"""For `rlibzfs_events_seek()`: before the oldest event that the kernel keeps."""

RLIBZFS_EVENTS_END = 2**64 - 1
"""For `rlibzfs_events_seek()`: after the newest event."""


class rlibzfs_events(Structure):
    """A listing of the kernel's events."""


class rlibzfs_history(Structure):
    """A listing of a pool's history."""


class rlibzfs_history_record(Structure):
    """A record of a pool's history: a command of the ZFS tools, or an internal record, which is a change that the
    kernel made or a logged ioctl.
    """

    time: int
    """When, in seconds since the epoch."""
    command: bytes | None
    """The command line of a command, or NULL."""
    who: int
    """The user ID of the caller."""
    host: bytes | None
    """The host's name, or NULL."""
    zone: bytes | None
    """The zone's name, or NULL."""
    txg: int
    """The transaction group of a change."""
    internal_event: int
    """The number of a change that a release before feature flags logged."""
    internal_str: bytes | None
    """What a change did, or NULL."""
    internal_name: bytes | None
    """The name of a change, or NULL."""
    resource: bytes | None
    """The resource that a change was made to, or NULL."""
    resource_id: int
    """That resource's object number."""
    ioctl: bytes | None
    """The name of a logged ioctl, or NULL."""
    input: rlibzfs_nvlist
    """The arguments of a logged ioctl."""
    output: rlibzfs_nvlist
    """What a logged ioctl returned."""
    output_size: int
    """The packed size of what a logged ioctl returned when it was too large to log."""
    errnum: int
    """The error number of a logged ioctl that failed."""
    elapsed_ns: int
    """How long a logged ioctl took, in nanoseconds."""
    other: rlibzfs_nvlist
    """The pairs that have no field here, if there are any."""


class rlibzfs_event(Structure):
    """An event that the kernel posted: a fault report, whose class starts with `ereport.`, or a notice that something
    changed, whose class starts with `sysevent.` or `resource.`.
    """

    eid: int
    """The event's number, which counts up from 1 since the module was loaded."""
    event_class: bytes
    """The class, such as `sysevent.fs.zfs.history_event` or `ereport.fs.zfs.checksum`."""
    time_sec: int
    """When the kernel posted it, in seconds since the epoch."""
    time_nsec: int
    """The nanoseconds that come on top of `time_sec`."""
    dropped: int
    """How many events the listing missed just before this one, because the kernel dropped or did not post them."""
    pool: bytes | None
    """The pool that it is about, or NULL."""
    pool_guid: int
    """The pool's GUID."""
    vdev_guid: int
    """The GUID of the vdev that it is about."""
    vdev_path: bytes | None
    """The path of that vdev, or NULL."""
    vdev_state: int  # VdevState
    """The state that the vdev was in, or 0 for an event that does not say."""
    history: _Pointer[rlibzfs_history_record]
    """The internal record of the pool's history that a `sysevent.fs.zfs.history_event` is about, and otherwise NULL."""
    list: rlibzfs_nvlist
    """Every pair of the event."""


class rlibzfs_pool_history_args(Structure):
    """What `rlibzfs_pool_history()` lists."""

    pool: bytes
    """The pool. It has to be given."""
    offset: int
    """Where to start: 0, or what `rlibzfs_history_offset()` returned."""
    include_internal: bool
    """Lists the internal records too."""


class rlibzfs_error_entry(Structure):
    """An object of which a pool could not read a block."""

    objset: int
    """The objset number of the resource, or 0 for the pool's own metadata."""
    object: int
    """The object's number within it."""


class rlibzfs_error_entries(Structure):
    """The objects in a pool's error log."""

    items: _Pointer[rlibzfs_error_entry]
    """The objects."""
    count: int
    """How many there are."""


rlibzfs_history_record._fields_ = [("time", c_uint64), ("command", c_char_p), ("who", c_uint64), ("host", c_char_p),
    ("zone", c_char_p), ("txg", c_uint64), ("internal_event", c_uint64), ("internal_str", c_char_p),
    ("internal_name", c_char_p), ("resource", c_char_p), ("resource_id", c_uint64), ("ioctl", c_char_p),
    ("input", rlibzfs_nvlist), ("output", rlibzfs_nvlist), ("output_size", c_uint64), ("errnum", c_uint64),
    ("elapsed_ns", c_uint64), ("other", rlibzfs_nvlist)]
rlibzfs_event._fields_ = [("eid", c_uint64), ("event_class", c_char_p), ("time_sec", c_int64),
    ("time_nsec", c_int64), ("dropped", c_uint64), ("pool", c_char_p), ("pool_guid", c_uint64), ("vdev_guid", c_uint64),
    ("vdev_path", c_char_p), ("vdev_state", c_uint), ("history", POINTER(rlibzfs_history_record)),
    ("list", rlibzfs_nvlist)]
rlibzfs_pool_history_args._fields_ = [("pool", c_char_p), ("offset", c_uint64), ("include_internal", c_bool)]
rlibzfs_error_entry._fields_ = [("objset", c_uint64), ("object", c_uint64)]
rlibzfs_error_entries._fields_ = [("items", POINTER(rlibzfs_error_entry)), ("count", c_size_t)]
