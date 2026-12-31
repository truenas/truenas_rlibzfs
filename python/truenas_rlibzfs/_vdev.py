# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The vdevs of pools."""

from __future__ import annotations

import ctypes
import os
from typing import TYPE_CHECKING, NamedTuple

from . import abi
from ._call import fields, from_c, last_error, number, optional
from .abi import Health, VdevClass

if TYPE_CHECKING:
    from ctypes import _Pointer


class VdevStats(NamedTuple):
    """The statistics of a vdev. The bytes are those of the vdev's own space."""

    timestamp: int
    """Nanoseconds since the vdev was loaded."""
    state: int
    """A `VdevState`, or the number of a state that only a newer ZFS module has."""
    aux: int
    """Why it is in its state: a `VdevAux`, or the number of a reason that only a newer ZFS module has."""
    health: Health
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
    ops: tuple[int, ...]
    """How many I/Os it did: none, reads, writes, frees, claims, and flushes and trims together."""
    bytes: tuple[int, ...]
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
    fragmentation: int | None
    """Its fragmentation in percent, unless it cannot be known."""
    initialize_bytes_done: int
    """Bytes initialized."""
    initialize_bytes_est: int
    """Bytes to initialize."""
    initialize_state: int
    """How far initializing got: an `ActionState`, or a number that only a newer ZFS module has."""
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
    trim_state: int
    """How far trimming got: an `ActionState`, or a number that only a newer ZFS module has."""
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


class IoClassStats(NamedTuple):
    """The I/Os of one class. Each histogram counts those from a power of two up to the next."""

    pending: int
    """How many wait in the queue."""
    active: int
    """How many the device works on."""
    queue_wait: tuple[int, ...]
    """By the nanoseconds that they waited in the queue."""
    individual_sizes: tuple[int, ...]
    """Those issued on their own, by their bytes."""
    aggregated_sizes: tuple[int, ...]
    """Those that the queue put together from several, by their bytes."""


class VdevIoStats(NamedTuple):
    """The queues and histograms of a vdev's I/O, as `zpool iostat -qrw` shows them."""

    sync_read: IoClassStats
    """Synchronous reads."""
    sync_write: IoClassStats
    """Synchronous writes."""
    async_read: IoClassStats
    """Asynchronous reads."""
    async_write: IoClassStats
    """Asynchronous writes."""
    scrub: IoClassStats
    """The I/Os of scrubs and resilvers."""
    trim: IoClassStats
    """Trims."""
    rebuild: IoClassStats
    """The I/Os of sequential rebuilds."""
    read_total_wait: tuple[int, ...]
    """Reads by the nanoseconds from when they were queued until they were done."""
    write_total_wait: tuple[int, ...]
    """Writes by the nanoseconds from when they were queued until they were done."""
    read_disk_wait: tuple[int, ...]
    """Reads by the nanoseconds that the device took."""
    write_disk_wait: tuple[int, ...]
    """Writes by the nanoseconds that the device took."""


class Vdev(NamedTuple):
    """A vdev of a pool."""

    name: str
    """The name, such as `mirror-0` or `/dev/sda1`."""
    vdev_type: str
    """The type, such as `mirror`, `raidz`, `disk`, `file`, `spare`, `replacing`, `hole` or `indirect`."""
    type_name: str
    """The type with its layout, such as `raidz2` or `draid2:4d:6c:0s`, and otherwise as `vdev_type`."""
    vdev_class: VdevClass
    """The class of a top-level vdev, hot spare or cache device."""
    guid: int
    """The GUID."""
    top_guid: int | None
    """The GUID of its top-level vdev, which for a distributed spare is the dRAID vdev that it belongs to."""
    path: str | None
    """The path that the pool has for a device, which can be a symbolic link."""
    stats: VdevStats | None
    """The statistics, unless the kernel could not read the pool's vdevs."""
    io_stats: VdevIoStats | None
    """The queues and histograms of its I/O, if they were asked for."""
    children: tuple[Vdev, ...]
    """The vdevs beneath it."""


def vdev_stats(stats: abi.rlibzfs_vdev_stats) -> VdevStats:
    return VdevStats(*fields(stats, VdevStats._fields))._replace(
        health=Health(stats.health),
        ops=tuple(stats.ops),
        bytes=tuple(stats.bytes),
        fragmentation=number(stats.fragmentation),
    )


def _histogram(histogram: abi.rlibzfs_histogram) -> tuple[int, ...]:
    return tuple(histogram.items[: histogram.count])


def _io_class(stats: abi.rlibzfs_io_class_stats) -> IoClassStats:
    return IoClassStats(
        stats.pending,
        stats.active,
        _histogram(stats.queue_wait),
        _histogram(stats.individual_sizes),
        _histogram(stats.aggregated_sizes),
    )


def io_stats(stats: abi.rlibzfs_vdev_io_stats) -> VdevIoStats:
    return VdevIoStats(
        _io_class(stats.sync_read),
        _io_class(stats.sync_write),
        _io_class(stats.async_read),
        _io_class(stats.async_write),
        _io_class(stats.scrub),
        _io_class(stats.trim),
        _io_class(stats.rebuild),
        _histogram(stats.read_total_wait),
        _histogram(stats.write_total_wait),
        _histogram(stats.read_disk_wait),
        _histogram(stats.write_disk_wait),
    )


def vdev(vdev: abi.rlibzfs_vdev) -> Vdev:
    return Vdev(
        from_c(vdev.name),
        from_c(vdev.vdev_type),
        from_c(vdev.type_name),
        VdevClass(vdev.vdev_class),
        vdev.guid,
        number(vdev.top_guid),
        optional(vdev.path),
        vdev_stats(vdev.stats.contents) if vdev.stats else None,
        io_stats(vdev.io_stats.contents) if vdev.io_stats else None,
        vdevs(vdev.children, vdev.num_children),
    )


def vdevs(items: _Pointer[abi.rlibzfs_vdev], count: int) -> tuple[Vdev, ...]:
    return tuple(map(vdev, items[:count]))


def clear_vdev_label(path: str) -> int:
    """Clears the labels of a disk, partition or file, as `zpool labelclear -f` does, so that no pool is found on it.
    Returns how many of its four labels it cleared. It fails with `EBUSY` for a disk or partition that is in use, such
    as one of an imported pool, but does not notice that a pool uses a file.
    """
    # ZFS writes to a disk past the page cache, which may hold an older label.
    device = os.open(path, os.O_RDWR | os.O_EXCL | os.O_DIRECT)
    cleared = ctypes.c_size_t()
    try:
        if abi.load().rlibzfs_clear_vdev_label(device, cleared):
            raise last_error()
    finally:
        os.close(device)
    return cleared.value
