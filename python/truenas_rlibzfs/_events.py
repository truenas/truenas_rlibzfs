# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The kernel's events, and the history and the error log of a pool."""

from __future__ import annotations

import ctypes
import errno
from typing import TYPE_CHECKING, NamedTuple

from . import abi
from ._call import Handle, Listing, from_c, last_error, number, optional, to_c

if TYPE_CHECKING:
    from ctypes import _Pointer


class HistoryRecord(NamedTuple):
    """A record of a pool's history: a command of the ZFS tools, or an internal record, which is a change that the
    kernel made or a logged ioctl. What an ioctl took and returned is only in `abi`.
    """

    time: int | None
    """When, in seconds since the epoch."""
    command: str | None
    """The command line of a command."""
    who: int | None
    """The user ID of the caller."""
    host: str | None
    """The host's name."""
    zone: str | None
    """The zone's name."""
    txg: int | None
    """The transaction group of a change."""
    internal_event: int | None
    """The number of a change that a release before feature flags logged."""
    internal_str: str | None
    """What a change did."""
    internal_name: str | None
    """The name of a change."""
    resource: str | None
    """The resource that a change was made to."""
    resource_id: int | None
    """That resource's object number."""
    ioctl: str | None
    """The name of a logged ioctl."""
    errnum: int | None
    """The error number of a logged ioctl that failed."""
    elapsed_ns: int | None
    """How long a logged ioctl took, in nanoseconds."""


def _record(record: abi.rlibzfs_history_record) -> HistoryRecord:
    return HistoryRecord(
        number(record.time),
        optional(record.command),
        number(record.who),
        optional(record.host),
        optional(record.zone),
        number(record.txg),
        number(record.internal_event),
        optional(record.internal_str),
        optional(record.internal_name),
        optional(record.resource),
        number(record.resource_id),
        optional(record.ioctl),
        number(record.errnum),
        number(record.elapsed_ns),
    )


class Event(NamedTuple):
    """An event that the kernel posted: a fault report, whose class starts with `ereport.`, or a notice that something
    changed, whose class starts with `sysevent.` or `resource.`. What else the kernel says in it is only in `abi`.
    """

    eid: int
    """The event's number, which counts up from 1 since the module was loaded."""
    event_class: str
    """The class, such as `sysevent.fs.zfs.history_event` or `ereport.fs.zfs.checksum`."""
    time_sec: int
    """When the kernel posted it, in seconds since the epoch."""
    time_nsec: int
    """The nanoseconds that come on top of `time_sec`."""
    dropped: int
    """How many events the listing missed just before this one, because the kernel dropped or did not post them."""
    pool: str | None
    """The pool that it is about."""
    pool_guid: int | None
    """The pool's GUID."""
    vdev_guid: int | None
    """The GUID of the vdev that it is about."""
    vdev_path: str | None
    """The path of that vdev."""
    vdev_state: int | None
    """The state that the vdev was in: a `VdevState`, or a number that only a newer ZFS module has. A fault report does
    not say.
    """
    history: HistoryRecord | None
    """The internal record of the pool's history that a `sysevent.fs.zfs.history_event` is about."""


def _event(event: abi.rlibzfs_event) -> Event:
    return Event(
        event.eid,
        from_c(event.event_class),
        event.time_sec,
        event.time_nsec,
        event.dropped,
        optional(event.pool),
        number(event.pool_guid),
        number(event.vdev_guid),
        optional(event.vdev_path),
        event.vdev_state or None,
        _record(event.history.contents) if event.history else None,
    )


class EventCalls(Handle):
    """The calls on what the kernel posted and what a pool recorded."""

    def events(self, *, blocking: bool = False, skip_existing: bool = False) -> Listing[Event]:
        """Lists the kernel's events of every pool, from the oldest that it keeps, or with `skip_existing` only those
        that it posts from now on. With `blocking` the iterator waits for the next event rather than end at the newest.
        """

        def read(events: _Pointer[abi.rlibzfs_events]) -> _Pointer[abi.rlibzfs_event]:
            while not (event := self._lib.rlibzfs_events_read(events)) and ctypes.get_errno() == errno.EINTR:
                pass
            return event

        events = self._lib.rlibzfs_events(self._zfs)
        listing = Listing(events, read, self._lib.rlibzfs_events_close, _event)
        self._done(self._lib.rlibzfs_events_set_blocking(events, blocking))
        if skip_existing:
            self._done(self._lib.rlibzfs_events_seek(events, abi.RLIBZFS_EVENTS_END))
        return listing

    def pool_history(self, *, pool: str, include_internal: bool = False) -> Listing[HistoryRecord]:
        """Lists the commands in a pool's history, oldest first, and with `include_internal` the internal records."""
        args = abi.rlibzfs_pool_history_args()
        args.pool = to_c(pool)
        args.include_internal = include_internal
        listing = self._lib.rlibzfs_pool_history(self._zfs, args)
        return Listing(listing, self._lib.rlibzfs_history_read, self._lib.rlibzfs_history_close, _record)

    def error_log(self, pool: str) -> tuple[str, ...]:
        """What a pool has permanent errors in, as `zpool status -v` names it: a file by its path when its filesystem is
        mounted, and otherwise the resource with the path or the numbers.
        """
        name = to_c(pool)

        def path(entry: abi.rlibzfs_error_entry) -> str:
            text = self._lib.rlibzfs_error_entry_path(self._zfs, name, entry)
            if text is None:
                raise last_error()
            try:
                return from_c(ctypes.string_at(text))
            finally:
                self._lib.rlibzfs_free(text)

        entries = self._lib.rlibzfs_error_log(self._zfs, name)
        return self._taken(entries, lambda log: tuple(map(path, log.items[: log.count])))
