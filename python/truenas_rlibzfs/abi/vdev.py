# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""Vdevs, their statistics and the labels of devices."""

from __future__ import annotations

from ctypes import POINTER, Array, Structure, c_bool, c_char_p, c_size_t, c_uint, c_uint64
from enum import IntEnum
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["Health", "VdevState", "VdevClass", "PoolState", "VdevAux", "ActionState", "RebuildState",
    "rlibzfs_vdev_properties_args", "rlibzfs_vdev_stats", "rlibzfs_histogram", "rlibzfs_io_class_stats",
    "rlibzfs_vdev_io_stats", "rlibzfs_rebuild_stats", "rlibzfs_vdev", "rlibzfs_vdev_label", "rlibzfs_vdev_name_args"]


class Health(IntEnum):
    """The health of a pool or vdev, as `zpool list` and `zpool status` show it."""

    NONE = 0
    """Not read."""
    ONLINE = 1
    """Every vdev works."""
    DEGRADED = 2
    """It works with reduced redundancy."""
    FAULTED = 3
    """It cannot be used."""
    OFFLINE = 4
    """It is offline."""
    UNAVAIL = 5
    """It cannot be opened."""
    REMOVED = 6
    """The device was removed."""
    SPLIT = 7
    """It was split off into another pool."""
    SUSPENDED = 8
    """I/O to the pool is suspended."""
    UNKNOWN = 9
    """It is in a state without a name."""


class VdevState(IntEnum):
    """The state of a vdev."""

    UNKNOWN = 0
    """Not opened yet."""
    CLOSED = 1
    """Closed."""
    OFFLINE = 2
    """Taken offline by an administrator."""
    REMOVED = 3
    """Removed from the system."""
    CANT_OPEN = 4
    """Could not be opened, for the reason in `aux`."""
    FAULTED = 5
    """Faulted by too many errors or by an administrator."""
    DEGRADED = 6
    """Works, but its redundancy is reduced."""
    HEALTHY = 7
    """Works."""


class VdevClass(IntEnum):
    """A class of a pool's top-level vdevs, hot spares and cache devices, as `zpool status` groups them."""

    NONE = 0
    """None, as for a vdev beneath another, and for what a removed log device or vdev left."""
    STORAGE = 1
    """It holds the pool's data."""
    LOG = 2
    """It holds the intent log."""
    SPECIAL = 3
    """It holds metadata and small blocks."""
    DEDUP = 4
    """It holds the dedup tables."""
    CACHE = 5
    """A cache device."""
    SPARE = 6
    """A hot spare."""


class PoolState(IntEnum):
    """The state of a pool in its configuration or in the label of a device."""

    ACTIVE = 0
    """Imported."""
    EXPORTED = 1
    """Exported."""
    DESTROYED = 2
    """Destroyed."""
    SPARE = 3
    """The label of a hot spare."""
    L2CACHE = 4
    """The label of a cache device."""
    UNINITIALIZED = 5
    """Being created."""
    UNAVAIL = 6
    """Could not be opened."""
    POTENTIALLY_ACTIVE = 7
    """Another host may have it imported."""


class VdevAux(IntEnum):
    """Why a vdev is in its state."""

    NONE = 0
    """No reason."""
    OPEN_FAILED = 1
    """The device could not be opened."""
    CORRUPT_DATA = 2
    """The data on it is corrupt."""
    NO_REPLICAS = 3
    """Too few of its children work."""
    BAD_GUID_SUM = 4
    """The sum of the vdevs' GUIDs does not match the label."""
    TOO_SMALL = 5
    """The device is too small."""
    BAD_LABEL = 6
    """The label is bad."""
    VERSION_NEWER = 7
    """Its version on disk is newer than the module's."""
    VERSION_OLDER = 8
    """Its version on disk is older than the module supports."""
    UNSUP_FEAT = 9
    """The pool uses features that the module does not support."""
    SPARED = 10
    """A hot spare took its place."""
    ERR_EXCEEDED = 11
    """It had too many errors."""
    IO_FAILURE = 12
    """I/O failed."""
    BAD_LOG = 13
    """The intent log could not be read."""
    EXTERNAL = 14
    """Faulted from outside ZFS."""
    SPLIT_POOL = 15
    """Split off into another pool."""
    BAD_ASHIFT = 16
    """Its ashift is not valid."""
    EXTERNAL_PERSIST = 17
    """Faulted from outside ZFS, across imports."""
    ACTIVE = 18
    """The pool is active on another host."""
    CHILDREN_OFFLINE = 19
    """All of its children are offline."""
    ASHIFT_TOO_BIG = 20
    """Its ashift is larger than the pool allows."""


class ActionState(IntEnum):
    """How far initializing or trimming a vdev got."""

    NONE = 0
    """It never ran."""
    ACTIVE = 1
    """It is running."""
    CANCELED = 2
    """It was canceled."""
    SUSPENDED = 3
    """It is suspended."""
    COMPLETE = 4
    """It finished."""


class RebuildState(IntEnum):
    """How far a sequential rebuild got."""

    NONE = 0
    """It never ran."""
    ACTIVE = 1
    """It is running."""
    CANCELED = 2
    """It was canceled."""
    COMPLETE = 3
    """It finished."""


class rlibzfs_vdev_properties_args(Structure):
    """What `rlibzfs_vdev_properties()` reads."""

    pool: bytes
    """The pool. It has to be given."""
    guid: int
    """The GUID of the vdev, which can be the pool's root or any beneath it."""


class rlibzfs_vdev_stats(Structure):
    """The statistics of a vdev. The bytes are those of the vdev's own space."""

    timestamp: int
    """Nanoseconds since the vdev was loaded."""
    state: int  # VdevState
    """The state."""
    aux: int  # VdevAux
    """Why it is in its state."""
    health: int  # Health
    """The state and its reason as `zpool status` shows them in one word."""
    alloc: int
    """Bytes allocated."""
    space: int
    """Bytes that it holds."""
    dspace: int
    """Bytes that it holds, less what RAID-Z needs for itself."""
    rsize: int
    """The size of a device that could replace it."""
    esize: int
    """Bytes that it could grow by."""
    ops: Array[c_uint64]
    """How many I/Os it did: none, reads, writes, frees, claims, and flushes and trims together."""
    bytes: Array[c_uint64]
    """How many bytes they moved, in the same order."""
    read_errors: int
    """Read errors."""
    write_errors: int
    """Write errors."""
    checksum_errors: int
    """Checksum errors."""
    initialize_errors: int
    """Errors while initializing."""
    self_healed: int
    """Bytes repaired."""
    scan_removing: bool
    """Whether it is being removed."""
    scan_processed: int
    """Bytes that the current scan processed on it."""
    fragmentation: int
    """Its fragmentation in percent, or `RLIBZFS_NONE` when it cannot be known."""
    initialize_bytes_done: int
    """Bytes initialized."""
    initialize_bytes_est: int
    """Bytes to initialize."""
    initialize_state: int  # ActionState
    """How far initializing got."""
    initialize_action_time: int
    """When initializing last changed its state, in seconds since the epoch."""
    checkpoint_space: int
    """Bytes that the pool's checkpoint holds on it."""
    resilver_deferred: bool
    """Whether a resilver is deferred."""
    slow_ios: int
    """I/Os that took longer than the `zio_slow_io_ms` of the module."""
    trim_errors: int
    """Errors while trimming."""
    trim_notsup: bool
    """Whether the device cannot trim."""
    trim_bytes_done: int
    """Bytes trimmed."""
    trim_bytes_est: int
    """Bytes to trim."""
    trim_state: int  # ActionState
    """How far trimming got."""
    trim_action_time: int
    """When trimming last changed its state, in seconds since the epoch."""
    rebuild_processed: int
    """Bytes rebuilt."""
    configured_ashift: int
    """The ashift that it was configured with."""
    logical_ashift: int
    """The device's logical ashift."""
    physical_ashift: int
    """The device's physical ashift."""
    noalloc: bool
    """Whether nothing is allocated on it any more."""
    pspace: int
    """The device's physical size."""
    dio_verify_errors: int
    """Direct I/O writes whose checksums did not verify."""


class rlibzfs_histogram(Structure):
    """How often each range of values occurred. Entry `i` counts what was from 2^`i` up to 2^(`i` + 1), but the first
    entry also what was smaller, and the last what was larger.
    """

    items: _Pointer[c_uint64]
    """The counts."""
    count: int
    """How many there are."""


class rlibzfs_io_class_stats(Structure):
    """The I/Os of a class that ZFS queues apart from the others. A histogram counts those that succeeded since the pool
    was imported.
    """

    pending: int
    """How many wait in the queue."""
    active: int
    """How many the device works on."""
    queue_wait: rlibzfs_histogram
    """By the nanoseconds that they waited in the queue."""
    individual_sizes: rlibzfs_histogram
    """Those issued on their own, by their bytes."""
    aggregated_sizes: rlibzfs_histogram
    """Those that the queue put together from several, by their bytes."""


class rlibzfs_vdev_io_stats(Structure):
    """The queues of a vdev's I/O as they were when the kernel answered, and histograms of the I/Os that succeeded since
    the pool was imported.
    """

    sync_read: rlibzfs_io_class_stats
    """Synchronous reads."""
    sync_write: rlibzfs_io_class_stats
    """Synchronous writes."""
    async_read: rlibzfs_io_class_stats
    """Asynchronous reads."""
    async_write: rlibzfs_io_class_stats
    """Asynchronous writes."""
    scrub: rlibzfs_io_class_stats
    """The I/Os of scrubs and resilvers."""
    trim: rlibzfs_io_class_stats
    """Trims."""
    rebuild: rlibzfs_io_class_stats
    """The I/Os of sequential rebuilds."""
    read_total_wait: rlibzfs_histogram
    """Reads by the nanoseconds from when they were queued until they were done."""
    write_total_wait: rlibzfs_histogram
    """Writes by the nanoseconds from when they were queued until they were done."""
    read_disk_wait: rlibzfs_histogram
    """Reads by the nanoseconds that the device took."""
    write_disk_wait: rlibzfs_histogram
    """Writes by the nanoseconds that the device took."""


class rlibzfs_rebuild_stats(Structure):
    """The last or current sequential rebuild of a top-level vdev. Times are in seconds since the epoch."""

    state: int  # RebuildState
    """How far it got."""
    start_time: int
    """When it started."""
    end_time: int
    """When it ended."""
    scan_time_ms: int
    """Milliseconds that it ran."""
    bytes_scanned: int
    """Allocated bytes that it scanned."""
    bytes_issued: int
    """Bytes that it read."""
    bytes_rebuilt: int
    """Bytes that it rebuilt."""
    bytes_est: int
    """Bytes that it has to scan."""
    errors: int
    """Errors that it met."""
    pass_time_ms: int
    """Milliseconds that the current pass ran."""
    pass_bytes_scanned: int
    """Bytes that the current pass scanned."""
    pass_bytes_issued: int
    """Bytes that the current pass rebuilt."""
    pass_bytes_skipped: int
    """Bytes that the current pass skipped."""


class rlibzfs_vdev(Structure):
    """A vdev in a pool's configuration."""

    name: bytes
    """The name that `zpool status` gives it, such as `mirror-0` or `sda1`, or `root-0` for the root of the tree."""
    vdev_type: bytes
    """The type, such as `root`, `mirror`, `raidz`, `draid`, `disk`, `file`, `spare`, `replacing`, `hole` or `indirect`.
    """
    type_name: bytes
    """The type with its layout, such as `raidz2` or `draid2:4d:6c:0s`, and otherwise as `vdev_type`."""
    vdev_class: int  # VdevClass
    """The class of a top-level vdev, hot spare or cache device."""
    id: int
    """The position among its siblings."""
    guid: int
    """The GUID."""
    path: bytes | None
    """The path of a device, or NULL."""
    devid: bytes | None
    """The device id of a device, or NULL."""
    phys_path: bytes | None
    """The physical path of a device, or NULL."""
    enc_sysfs_path: bytes | None
    """The path of a device's enclosure slot in sysfs, or NULL."""
    whole_disk: bool
    """Whether ZFS partitioned the whole disk."""
    is_log: bool
    """Whether a top-level vdev is a log device."""
    is_hole: bool
    """Whether a top-level vdev is the hole that a removed log device left."""
    alloc_bias: bytes | None
    """The allocation class of a top-level vdev, `log`, `special` or `dedup`, or NULL."""
    nparity: int
    """The parity of a RAID-Z or dRAID vdev."""
    draid_ndata: int
    """The data disks in each redundancy group of a dRAID vdev."""
    draid_nspares: int
    """The distributed spares of a dRAID vdev."""
    draid_ngroups: int
    """The redundancy groups of a dRAID vdev."""
    top_guid: int
    """The GUID of its top-level vdev, which for a distributed spare is the dRAID vdev that it belongs to."""
    ashift: int
    """The ashift of a top-level vdev."""
    asize: int
    """The size of a top-level vdev that can be allocated."""
    not_present: bool
    """Whether the device was missing when the pool was imported."""
    offline: bool
    """Whether an administrator took it offline."""
    faulted: bool
    """Whether it is faulted across imports."""
    degraded: bool
    """Whether it is degraded across imports."""
    removed: bool
    """Whether it was removed."""
    is_spare: bool
    """Whether it is a hot spare in use."""
    unspare: bool
    """Whether it is a spare that will be detached once the vdev that it replaced is back."""
    non_allocating: bool
    """Whether nothing is allocated on the top-level vdev any more."""
    removing: bool
    """Whether the top-level vdev is being removed."""
    raidz_expanding: bool
    """Whether the RAID-Z vdev is being expanded."""
    resilver_txg: int
    """The transaction group that a resilver of it started in."""
    rebuild_txg: int
    """The transaction group that a rebuild of it started in."""
    stats: _Pointer[rlibzfs_vdev_stats]
    """The statistics, or NULL in a label."""
    io_stats: _Pointer[rlibzfs_vdev_io_stats]
    """The queues and histograms of its I/O, or NULL unless `RLIBZFS_POOL_IO_STATS` was asked for."""
    rebuild: _Pointer[rlibzfs_rebuild_stats]
    """The last or current sequential rebuild of a top-level vdev, or NULL."""
    children: _Pointer[rlibzfs_vdev]
    """The vdevs beneath it."""
    num_children: int
    """How many there are, which is 0 for a device."""


class rlibzfs_vdev_label(Structure):
    """A label that ZFS wrote to a device, which says what the device is part of. It is as old as the last change of the
    pool's configuration that reached the device. A hot spare or cache device has only its GUID, its state, the version,
    its paths and, for a cache device, its ashift.
    """

    guid: int
    """The device's GUID."""
    state: int  # PoolState
    """The pool's state when the label was written, or `PoolState.SPARE` or `PoolState.L2CACHE`."""
    copies: int
    """How many of the device's four labels hold the GUID."""
    version: int
    """The pool's version on disk, 5000 once it has feature flags."""
    pool: bytes | None
    """The pool's name, or NULL."""
    pool_guid: int
    """The pool's GUID."""
    txg: int
    """The transaction group that the label was written in."""
    hostid: int
    """The id of the host that had the pool imported."""
    hostname: bytes | None
    """The name of that host, or NULL."""
    comment: bytes | None
    """The pool's `comment` property, or NULL."""
    compatibility: bytes | None
    """The pool's `compatibility` property, or NULL."""
    top_guid: int
    """The GUID of the top-level vdev that the device is part of."""
    vdev_children: int
    """How many top-level vdevs the pool has, with the holes that removed ones left."""
    vdev_tree: _Pointer[rlibzfs_vdev]
    """The top-level vdev that the device is part of, or NULL."""
    path: bytes | None
    """The path of a hot spare or cache device, or NULL. That of any other is in `vdev_tree`."""
    devid: bytes | None
    """The device id of a hot spare or cache device, or NULL."""
    phys_path: bytes | None
    """The physical path of a hot spare or cache device, or NULL."""
    ashift: int
    """The ashift of a cache device."""


class rlibzfs_vdev_name_args(Structure):
    """How `name` names a vdev."""

    follow_links: bool
    """Names a device after the path that its symbolic links lead to."""
    full_path: bool
    """Names a disk by its whole path, such as `/dev/sda1` rather than `sda1`."""


rlibzfs_vdev_properties_args._fields_ = [("pool", c_char_p), ("guid", c_uint64)]
rlibzfs_vdev_stats._fields_ = [("timestamp", c_uint64), ("state", c_uint), ("aux", c_uint), ("health", c_uint),
    ("alloc", c_uint64), ("space", c_uint64), ("dspace", c_uint64), ("rsize", c_uint64), ("esize", c_uint64),
    ("ops", c_uint64 * 6), ("bytes", c_uint64 * 6), ("read_errors", c_uint64), ("write_errors", c_uint64),
    ("checksum_errors", c_uint64), ("initialize_errors", c_uint64), ("self_healed", c_uint64),
    ("scan_removing", c_bool), ("scan_processed", c_uint64), ("fragmentation", c_uint64),
    ("initialize_bytes_done", c_uint64), ("initialize_bytes_est", c_uint64), ("initialize_state", c_uint),
    ("initialize_action_time", c_uint64), ("checkpoint_space", c_uint64), ("resilver_deferred", c_bool),
    ("slow_ios", c_uint64), ("trim_errors", c_uint64), ("trim_notsup", c_bool), ("trim_bytes_done", c_uint64),
    ("trim_bytes_est", c_uint64), ("trim_state", c_uint), ("trim_action_time", c_uint64),
    ("rebuild_processed", c_uint64), ("configured_ashift", c_uint64), ("logical_ashift", c_uint64),
    ("physical_ashift", c_uint64), ("noalloc", c_bool), ("pspace", c_uint64), ("dio_verify_errors", c_uint64)]
rlibzfs_histogram._fields_ = [("items", POINTER(c_uint64)), ("count", c_size_t)]
rlibzfs_io_class_stats._fields_ = [("pending", c_uint64), ("active", c_uint64), ("queue_wait", rlibzfs_histogram),
    ("individual_sizes", rlibzfs_histogram), ("aggregated_sizes", rlibzfs_histogram)]
rlibzfs_vdev_io_stats._fields_ = [("sync_read", rlibzfs_io_class_stats), ("sync_write", rlibzfs_io_class_stats),
    ("async_read", rlibzfs_io_class_stats), ("async_write", rlibzfs_io_class_stats), ("scrub", rlibzfs_io_class_stats),
    ("trim", rlibzfs_io_class_stats), ("rebuild", rlibzfs_io_class_stats), ("read_total_wait", rlibzfs_histogram),
    ("write_total_wait", rlibzfs_histogram), ("read_disk_wait", rlibzfs_histogram),
    ("write_disk_wait", rlibzfs_histogram)]
rlibzfs_rebuild_stats._fields_ = [("state", c_uint), ("start_time", c_uint64), ("end_time", c_uint64),
    ("scan_time_ms", c_uint64), ("bytes_scanned", c_uint64), ("bytes_issued", c_uint64), ("bytes_rebuilt", c_uint64),
    ("bytes_est", c_uint64), ("errors", c_uint64), ("pass_time_ms", c_uint64), ("pass_bytes_scanned", c_uint64),
    ("pass_bytes_issued", c_uint64), ("pass_bytes_skipped", c_uint64)]
rlibzfs_vdev._fields_ = [("name", c_char_p), ("vdev_type", c_char_p), ("type_name", c_char_p),
    ("vdev_class", c_uint), ("id", c_uint64), ("guid", c_uint64), ("path", c_char_p), ("devid", c_char_p),
    ("phys_path", c_char_p), ("enc_sysfs_path", c_char_p), ("whole_disk", c_bool), ("is_log", c_bool),
    ("is_hole", c_bool), ("alloc_bias", c_char_p), ("nparity", c_uint64), ("draid_ndata", c_uint64),
    ("draid_nspares", c_uint64), ("draid_ngroups", c_uint64), ("top_guid", c_uint64), ("ashift", c_uint64),
    ("asize", c_uint64), ("not_present", c_bool), ("offline", c_bool), ("faulted", c_bool), ("degraded", c_bool),
    ("removed", c_bool), ("is_spare", c_bool), ("unspare", c_bool), ("non_allocating", c_bool), ("removing", c_bool),
    ("raidz_expanding", c_bool), ("resilver_txg", c_uint64), ("rebuild_txg", c_uint64),
    ("stats", POINTER(rlibzfs_vdev_stats)), ("io_stats", POINTER(rlibzfs_vdev_io_stats)),
    ("rebuild", POINTER(rlibzfs_rebuild_stats)), ("children", POINTER(rlibzfs_vdev)), ("num_children", c_size_t)]
rlibzfs_vdev_label._fields_ = [("guid", c_uint64), ("state", c_uint), ("copies", c_size_t), ("version", c_uint64),
    ("pool", c_char_p), ("pool_guid", c_uint64), ("txg", c_uint64), ("hostid", c_uint64), ("hostname", c_char_p),
    ("comment", c_char_p), ("compatibility", c_char_p), ("top_guid", c_uint64), ("vdev_children", c_uint64),
    ("vdev_tree", POINTER(rlibzfs_vdev)), ("path", c_char_p), ("devid", c_char_p), ("phys_path", c_char_p),
    ("ashift", c_uint64)]
rlibzfs_vdev_name_args._fields_ = [("follow_links", c_bool), ("full_path", c_bool)]
