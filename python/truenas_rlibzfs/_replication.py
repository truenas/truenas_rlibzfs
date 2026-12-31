# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Sending and receiving."""

from __future__ import annotations

from collections.abc import Iterable
import ctypes
from dataclasses import dataclass
from typing import NamedTuple
import weakref

from . import abi
from ._call import (
    Handle,
    NewProps,
    ZfsError,
    error,
    from_c,
    given_names,
    given_props,
    last_error,
    names,
    number,
    optional,
    optional_to_c,
    to_c,
    unsigned,
)
from ._key import NewEncryption, given_encryption


@dataclass(frozen=True, slots=True, kw_only=True)
class SendStream:
    """A stream, in the terms of `zfs send`."""

    snapshot: str
    """The snapshot to send."""
    from_name: str | None = None
    """The snapshot or bookmark that an incremental stream starts from, as `zfs send -i` takes it, or None for a full
    stream.
    """
    intermediates: bool = False
    """Sends each snapshot after `from_name` too, as `zfs send -I` does."""
    replicate: bool = False
    """Sends the filesystem or volume with everything beneath it, their properties and their snapshots, as `zfs send -R`
    does.
    """
    properties: bool = False
    """Sends the properties, as `zfs send -p` does."""
    large_blocks: bool = False
    """Sends blocks larger than 128 KiB as they are, as `zfs send -L` does."""
    embed_data: bool = False
    """Sends blocks that are embedded in their block pointers as they are, as `zfs send -e` does."""
    compressed: bool = False
    """Sends blocks as they are compressed on disk, as `zfs send -c` does."""
    raw: bool = False
    """Sends blocks as they are encrypted on disk, as `zfs send -w` does, which needs no key. It implies the three
    above.
    """


@dataclass(frozen=True, slots=True, kw_only=True)
class ResumeStream:
    """The rest of a stream that a resumable receive broke off, as `zfs send -t` sends it. The flags add to what the
    token says of the stream, and mean what they mean for a `SendStream`.
    """

    token: str
    """The `receive_resume_token` property of what was being received."""
    large_blocks: bool = False
    embed_data: bool = False
    compressed: bool = False
    raw: bool = False


class SendStatus(NamedTuple):
    """How far a send has got."""

    snapshot: str
    """The snapshot whose stream it is."""
    from_name: str | None
    """What the stream starts from if it is incremental."""
    bytes: int
    """Bytes written so far."""
    blocks: int
    """Blocks read so far."""
    estimate: int | None
    """The size in bytes that the kernel expects the stream to have, unless it could not tell."""
    stream_index: int
    """Which stream of the send it is, from 0. A send of several snapshots writes a stream for each."""
    stream_count: int
    """How many streams the send writes."""


class PropertyNotReceived(NamedTuple):
    """A property of a stream that could not be set."""

    resource: str
    """The filesystem, volume or snapshot."""
    property: str
    """The name of the property."""
    errnum: int
    """Why."""


class ReceiveSummary(NamedTuple):
    """What a receive did."""

    received: tuple[str, ...]
    """The snapshots received, in the order of the stream."""
    skipped: tuple[str, ...]
    """The snapshots of the stream that the target had already."""
    property_errors: tuple[PropertyNotReceived, ...]
    """The properties that could not be set."""
    not_cleared: tuple[str, ...]
    """The filesystems and volumes that keep properties of an earlier receive, which could not be cleared."""
    not_mounted: tuple[ZfsError, ...]
    """An error for each filesystem that could not be mounted, whose `subject` names it."""
    bytes_read: int
    """Bytes of the stream that the kernel read."""


class SendProgress:
    """Where `Zfs.send_status()` reads how far a send in another thread has got. One send at a time uses it."""

    def __init__(self) -> None:
        lib = abi.load()
        self._progress = lib.rlibzfs_new_send_progress()
        if not self._progress:
            raise last_error()
        weakref.finalize(self, lib.rlibzfs_free, self._progress).atexit = False


class ReplicationCancel:
    """What stops `Zfs.local_replicate()` from another thread."""

    def __init__(self) -> None:
        self._lib = abi.load()
        self._cancel = self._lib.rlibzfs_new_replication_cancel()
        if not self._cancel:
            raise last_error()
        weakref.finalize(self, self._lib.rlibzfs_free, self._cancel).atexit = False

    def cancel(self) -> None:
        """Stops the replications that it was given to, and any that it is given to later. One whose stream had not all
        been moved fails with `Code.REPLICATION_CANCELLED`.
        """
        if self._lib.rlibzfs_cancel_replication(self._cancel):
            raise last_error()


def _give_stream(out: abi.rlibzfs_send_stream, stream: SendStream) -> None:
    out.snapshot = to_c(stream.snapshot)
    out.from_name = optional_to_c(stream.from_name)
    out.intermediates = stream.intermediates
    out.replicate = stream.replicate
    out.properties = stream.properties
    out.large_blocks = stream.large_blocks
    out.embed_data = stream.embed_data
    out.compressed = stream.compressed
    out.raw = stream.raw


def _give_resumed(out: abi.rlibzfs_resume_stream, stream: ResumeStream) -> None:
    out.token = to_c(stream.token)
    out.large_blocks = stream.large_blocks
    out.embed_data = stream.embed_data
    out.compressed = stream.compressed
    out.raw = stream.raw


def _give_receive(
    out: abi.rlibzfs_receive_args | abi.rlibzfs_local_replicate_args,
    target: str,
    force: bool,
    resumable: bool,
    no_mount: bool,
    origin: str | None,
    props: NewProps | None,
    exclude: Iterable[str],
    encryption: NewEncryption | None,
) -> None:
    out.target = to_c(target)
    out.force = force
    out.resumable = resumable
    out.no_mount = no_mount
    out.origin = optional_to_c(origin)
    out.props, out.num_props = given_props(props)
    out.exclude, out.num_exclude = given_names(exclude)
    out.encryption = given_encryption(encryption)


def _status(status: abi.rlibzfs_send_status) -> SendStatus:
    return SendStatus(
        from_c(status.snapshot),
        optional(status.from_name),
        status.bytes,
        status.blocks,
        number(status.estimate),
        status.stream_index,
        status.stream_count,
    )


def _summary(summary: abi.rlibzfs_receive_summary) -> ReceiveSummary:
    return ReceiveSummary(
        names(summary.received, summary.num_received),
        names(summary.skipped, summary.num_skipped),
        tuple(
            PropertyNotReceived(from_c(item.resource), from_c(item.property), item.errnum)
            for item in summary.property_errors[: summary.num_property_errors]
        ),
        names(summary.not_cleared, summary.num_not_cleared),
        tuple(map(error, summary.not_mounted[: summary.num_not_mounted])),
        summary.bytes_read,
    )


class ReplicationCalls(Handle):
    """The calls that send and receive."""

    def send(self, *, stream: SendStream, output: int, progress: SendProgress | None = None) -> None:
        """Writes a stream to the descriptor `output`, as `zfs send` does, and returns once all of it is written."""
        args = abi.rlibzfs_send_args()
        _give_stream(args.stream, stream)
        args.output = output
        if progress is not None:
            args.progress = progress._progress
        self._done(self._lib.rlibzfs_send(self._zfs, args))

    def resume_send(self, *, stream: ResumeStream, output: int, progress: SendProgress | None = None) -> None:
        """Writes the rest of a stream that a resumable receive broke off to the descriptor `output`."""
        args = abi.rlibzfs_resume_send_args()
        _give_resumed(args.stream, stream)
        args.output = output
        if progress is not None:
            args.progress = progress._progress
        self._done(self._lib.rlibzfs_resume_send(self._zfs, args))

    def estimate_send_size(self, stream: SendStream) -> int:
        """The size in bytes that the kernel expects a stream to have, as `zfs send -nv` prints it."""
        args = abi.rlibzfs_send_stream()
        _give_stream(args, stream)
        size = ctypes.c_uint64()
        self._done(self._lib.rlibzfs_estimate_send_size(self._zfs, args, size))
        return size.value

    def send_status(self, progress: SendProgress) -> SendStatus | None:
        """Reads how far a send of this process has got, or None while it writes no stream."""
        status = self._lib.rlibzfs_send_status(self._zfs, progress._progress)
        return self._taken(status, _status) if status or ctypes.get_errno() else None

    def receive(
        self,
        *,
        target: str,
        input: int,
        force: bool = False,
        resumable: bool = False,
        no_mount: bool = False,
        origin: str | None = None,
        props: NewProps | None = None,
        exclude: Iterable[str] = (),
        encryption: NewEncryption | None = None,
    ) -> ReceiveSummary:
        """Receives a stream from the descriptor `input`, as `zfs receive` does. It reads up to the last record of the
        stream and no further. When it fails, the snapshots of the stream before the one that failed stay received.

        `target` is the filesystem or volume that the stream makes or adds to, or the snapshot that a stream of one
        snapshot makes. What a stream has beneath the filesystem that it sends goes beneath this one.

        `force` rolls the target back to the snapshot that an incremental stream starts from, and replaces it with a
        full stream when it has no snapshots. A stream of a tree then also destroys what its sender destroyed.
        `resumable` keeps what was received when the receive breaks off, so that a `ResumeStream` can send the rest.
        `no_mount` mounts nothing.

        `origin` is the snapshot that the stream of one snapshot becomes a clone of. `props` are properties to set on
        what is received, whatever the stream has for them, and `exclude` names other properties, which are not received
        from the stream. `encryption` makes what is received an encryption root, but a raw stream keeps the key that it
        was encrypted with.
        """
        args = abi.rlibzfs_receive_args()
        _give_receive(args, target, force, resumable, no_mount, origin, props, exclude, encryption)
        args.input = input
        summary = ctypes.POINTER(abi.rlibzfs_receive_summary)()
        self._done(self._lib.rlibzfs_receive(self._zfs, args, summary))
        return self._taken(summary, _summary)

    def abort_resumable_receive(self, resource: str) -> None:
        """Discards what a resumable receive kept when it broke off, as `zfs receive -A` does. That is the filesystem or
        volume itself if the receive made it.
        """
        self._done(self._lib.rlibzfs_abort_resumable_receive(self._zfs, to_c(resource)))

    def local_replicate(
        self,
        *,
        stream: SendStream | ResumeStream,
        target: str,
        force: bool = False,
        resumable: bool = False,
        no_mount: bool = False,
        origin: str | None = None,
        props: NewProps | None = None,
        exclude: Iterable[str] = (),
        encryption: NewEncryption | None = None,
        progress: SendProgress | None = None,
        cancel: ReplicationCancel | None = None,
        pipe_size: int = 0,
    ) -> ReceiveSummary:
        """Sends a stream and receives it on this host, as `zfs send | zfs receive` does. The arguments are those of
        `send()` and `receive()`. What a `ResumeStream` adds is kept too when it breaks off again.

        `cancel` can stop the replication from another thread, and makes it a little slower. `pipe_size` is the size in
        bytes of the pipe between the send and the receive, or 0 for 1 MiB.
        """
        args = abi.rlibzfs_local_replicate_args()
        if isinstance(stream, SendStream):
            sent = abi.rlibzfs_send_stream()
            _give_stream(sent, stream)
            args.stream = ctypes.pointer(sent)
        else:
            resumed = abi.rlibzfs_resume_stream()
            _give_resumed(resumed, stream)
            args.resumed = ctypes.pointer(resumed)
        _give_receive(args, target, force, resumable, no_mount, origin, props, exclude, encryption)
        if progress is not None:
            args.progress = progress._progress
        if cancel is not None:
            args.cancel = cancel._cancel
        args.pipe_size = unsigned(pipe_size)
        summary = ctypes.POINTER(abi.rlibzfs_receive_summary)()
        self._done(self._lib.rlibzfs_local_replicate(self._zfs, args, summary))
        return self._taken(summary, _summary)
