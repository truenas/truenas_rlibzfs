# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""Send, receive and local replication."""

from __future__ import annotations

from ctypes import POINTER, Structure, c_bool, c_char_p, c_int, c_size_t, c_uint64
from typing import TYPE_CHECKING

from .error import rlibzfs_error
from .key import rlibzfs_new_encryption
from .props import rlibzfs_new_prop

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["rlibzfs_replication_cancel", "rlibzfs_send_progress", "rlibzfs_send_status", "rlibzfs_send_stream",
    "rlibzfs_send_args", "rlibzfs_resume_stream", "rlibzfs_resume_send_args", "rlibzfs_resume_token",
    "rlibzfs_receive_args", "rlibzfs_property_not_received", "rlibzfs_receive_summary", "rlibzfs_local_replicate_args"]


class rlibzfs_replication_cancel(Structure):
    """A way for another thread to stop a local replication."""


class rlibzfs_send_progress(Structure):
    """Where a send writes how far it has got, for another thread to read with `rlibzfs_send_status()`."""


class rlibzfs_send_status(Structure):
    """How far a send has got with the stream that it is writing."""

    snapshot: bytes
    """The snapshot whose stream it is."""
    from_name: bytes | None
    """What the stream starts from if it is incremental, or NULL."""
    bytes: int
    """Bytes written so far."""
    blocks: int
    """Blocks read so far."""
    estimate: int
    """The size in bytes that the kernel expects the stream to have."""
    stream_index: int
    """Which stream of the send it is, from 0. A send of several snapshots writes a stream for each."""
    stream_count: int
    """How many streams the send writes."""


class rlibzfs_send_stream(Structure):
    """A stream, in the terms of `zfs send`."""

    snapshot: bytes
    """The snapshot to send. It has to be given."""
    from_name: bytes | None
    """The snapshot or bookmark that an incremental stream starts from, as `zfs send -i` takes it, or NULL for a full
    stream.
    """
    intermediates: bool
    """Sends each snapshot after `from_name` too, as `zfs send -I` does."""
    replicate: bool
    """Sends the filesystem or volume with everything beneath it, their properties and their snapshots, as `zfs send -R`
    does.
    """
    properties: bool
    """Sends the properties, as `zfs send -p` does."""
    large_blocks: bool
    """Sends blocks larger than 128 KiB as they are, as `zfs send -L` does."""
    embed_data: bool
    """Sends blocks that are embedded in their block pointers as they are, as `zfs send -e` does."""
    compressed: bool
    """Sends blocks as they are compressed on disk, as `zfs send -c` does."""
    raw: bool
    """Sends blocks as they are encrypted on disk, as `zfs send -w` does, which needs no key. It implies the three
    above.
    """


class rlibzfs_send_args(Structure):
    """What `rlibzfs_send()` sends."""

    stream: rlibzfs_send_stream
    """The stream."""
    output: int
    """The descriptor that the stream goes to. It is open for writing and does not have `O_NONBLOCK`."""
    progress: _Pointer[rlibzfs_send_progress]
    """Where another thread can read how far the send has got, or NULL."""


class rlibzfs_resume_stream(Structure):
    """The rest of a stream that a resumable receive broke off, in the terms of `zfs send -t`. Its flags add to what the
    token says of the stream.
    """

    token: bytes
    """The `receive_resume_token` property of what was being received. It has to be given."""
    large_blocks: bool
    """As in `struct rlibzfs_send_stream`."""
    embed_data: bool
    """As in `struct rlibzfs_send_stream`."""
    compressed: bool
    """As in `struct rlibzfs_send_stream`."""
    raw: bool
    """As in `struct rlibzfs_send_stream`."""


class rlibzfs_resume_send_args(Structure):
    """What `rlibzfs_resume_send()` sends."""

    stream: rlibzfs_resume_stream
    """The stream."""
    output: int
    """The descriptor that the stream goes to, as for `rlibzfs_send()`."""
    progress: _Pointer[rlibzfs_send_progress]
    """Where another thread can read how far the send has got, or NULL."""


class rlibzfs_resume_token(Structure):
    """What a `receive_resume_token` says about the stream that was being received, and how far that got."""

    to_name: bytes
    """The snapshot that was sent, by its name where it was sent from."""
    to_guid: int
    """Its GUID."""
    from_guid: int
    """The GUID of what an incremental stream starts from."""
    object: int
    """The object that the receive got to."""
    offset: int
    """The offset in that object."""
    bytes: int
    """Bytes received."""
    large_blocks: bool
    """Whether the stream has large blocks."""
    embed_data: bool
    """Whether the stream has embedded blocks."""
    compressed: bool
    """Whether the stream has compressed blocks."""
    raw: bool
    """Whether the stream is raw."""
    saved: bool
    """Whether the stream sent what a receive that broke off had received."""
    redact_snaps: _Pointer[c_uint64]
    """The GUIDs of the snapshots that the stream was redacted with, or NULL if it was not redacted."""
    num_redact_snaps: int
    """How many there are."""
    book_redact_snaps: _Pointer[c_uint64]
    """The GUIDs of the snapshots that the bookmark it starts from was redacted with, or NULL if that was not redacted.
    """
    num_book_redact_snaps: int
    """How many there are."""


class rlibzfs_receive_args(Structure):
    """What `rlibzfs_receive()` receives."""

    target: bytes
    """The filesystem or volume that the stream makes or adds to, or the snapshot that a stream of one snapshot makes.
    What a stream has beneath the filesystem that it sends goes beneath this one. It has to be given.
    """
    input: int
    """The descriptor that the stream is read from, up to its last record and no further. It does not have `O_NONBLOCK`.
    """
    force: bool
    """Rolls the target back to the snapshot that an incremental stream starts from, and replaces it with a full stream
    when it has no snapshots, as `zfs receive -F` does. A stream of a tree also destroys what its sender destroyed.
    """
    resumable: bool
    """Keeps what was received when the receive breaks off, so that `rlibzfs_resume_send()` can send the rest."""
    no_mount: bool
    """Mounts nothing, as `zfs receive -u` does."""
    origin: bytes | None
    """The snapshot that the stream of one snapshot becomes a clone of, or NULL."""
    props: _Pointer[rlibzfs_new_prop]
    """Properties to set on what is received, whatever the stream has for them."""
    num_props: int
    """How many there are."""
    exclude: _Pointer[c_char_p]
    """The names of properties of the stream that are not received, as `zfs receive -x` takes them. None of them can be
    among `props`.
    """
    num_exclude: int
    """How many there are."""
    encryption: _Pointer[rlibzfs_new_encryption]
    """The key that makes what is received an encryption root, or NULL. A raw stream keeps the key that it was encrypted
    with.
    """


class rlibzfs_property_not_received(Structure):
    """A property that a receive could not set."""

    resource: bytes
    """The filesystem, volume or snapshot."""
    property: bytes
    """The name of the property."""
    errnum: int
    """Why, as a number of `errno.h`."""


class rlibzfs_receive_summary(Structure):
    """What a receive did, with what `zfs receive` would warn of."""

    received: _Pointer[c_char_p]
    """The snapshots received, in the order of the stream."""
    num_received: int
    """How many there are."""
    skipped: _Pointer[c_char_p]
    """The snapshots of the stream that the target had already."""
    num_skipped: int
    """How many there are."""
    property_errors: _Pointer[rlibzfs_property_not_received]
    """The properties that could not be set."""
    num_property_errors: int
    """How many there are."""
    not_cleared: _Pointer[c_char_p]
    """The filesystems and volumes that keep properties of an earlier receive, which could not be cleared."""
    num_not_cleared: int
    """How many there are."""
    not_mounted: _Pointer[rlibzfs_error]
    """An error for each filesystem that could not be mounted, whose `subject` names it."""
    num_not_mounted: int
    """How many there are."""
    bytes_read: int
    """Bytes of the stream that the kernel read."""


class rlibzfs_local_replicate_args(Structure):
    """What `rlibzfs_local_replicate()` replicates. The stream is in one of `stream` and `resumed`. The fields from
    `target` to `encryption` are those of `struct rlibzfs_receive_args`.
    """

    stream: _Pointer[rlibzfs_send_stream]
    """The stream to send, or NULL."""
    resumed: _Pointer[rlibzfs_resume_stream]
    """The rest of a stream that broke off, or NULL. What it adds is kept too when it breaks off again, whatever
    `resumable` says.
    """
    target: bytes
    """The filesystem, volume or snapshot that the stream goes to. It has to be given."""
    force: bool
    """Rolls the target back or replaces it."""
    resumable: bool
    """Keeps what was received when the replication breaks off."""
    no_mount: bool
    """Mounts nothing, as `zfs receive -u` does."""
    origin: bytes | None
    """The snapshot that the stream of one snapshot becomes a clone of, or NULL."""
    props: _Pointer[rlibzfs_new_prop]
    """Properties to set on what is received."""
    num_props: int
    """How many there are."""
    exclude: _Pointer[c_char_p]
    """The names of properties of the stream that are not received, none of which can be among `props`."""
    num_exclude: int
    """How many there are."""
    encryption: _Pointer[rlibzfs_new_encryption]
    """The key that makes what is received an encryption root, or NULL."""
    progress: _Pointer[rlibzfs_send_progress]
    """Where another thread can read how far the send has got, or NULL."""
    cancel: _Pointer[rlibzfs_replication_cancel]
    """What another thread can stop the replication with, or NULL. A replication that can be stopped is a little slower.
    """
    pipe_size: int
    """The size in bytes of the pipe between the send and the receive, or 0 for 1 MiB. The kernel rounds it up. When it
    refuses the size, the pipe has 1 MiB.
    """


rlibzfs_send_status._fields_ = [("snapshot", c_char_p), ("from_name", c_char_p), ("bytes", c_uint64),
    ("blocks", c_uint64), ("estimate", c_uint64), ("stream_index", c_size_t), ("stream_count", c_size_t)]
rlibzfs_send_stream._fields_ = [("snapshot", c_char_p), ("from_name", c_char_p), ("intermediates", c_bool),
    ("replicate", c_bool), ("properties", c_bool), ("large_blocks", c_bool), ("embed_data", c_bool),
    ("compressed", c_bool), ("raw", c_bool)]
rlibzfs_send_args._fields_ = [("stream", rlibzfs_send_stream), ("output", c_int),
    ("progress", POINTER(rlibzfs_send_progress))]
rlibzfs_resume_stream._fields_ = [("token", c_char_p), ("large_blocks", c_bool), ("embed_data", c_bool),
    ("compressed", c_bool), ("raw", c_bool)]
rlibzfs_resume_send_args._fields_ = [("stream", rlibzfs_resume_stream), ("output", c_int),
    ("progress", POINTER(rlibzfs_send_progress))]
rlibzfs_resume_token._fields_ = [("to_name", c_char_p), ("to_guid", c_uint64), ("from_guid", c_uint64),
    ("object", c_uint64), ("offset", c_uint64), ("bytes", c_uint64), ("large_blocks", c_bool), ("embed_data", c_bool),
    ("compressed", c_bool), ("raw", c_bool), ("saved", c_bool), ("redact_snaps", POINTER(c_uint64)),
    ("num_redact_snaps", c_size_t), ("book_redact_snaps", POINTER(c_uint64)), ("num_book_redact_snaps", c_size_t)]
rlibzfs_receive_args._fields_ = [("target", c_char_p), ("input", c_int), ("force", c_bool), ("resumable", c_bool),
    ("no_mount", c_bool), ("origin", c_char_p), ("props", POINTER(rlibzfs_new_prop)), ("num_props", c_size_t),
    ("exclude", POINTER(c_char_p)), ("num_exclude", c_size_t), ("encryption", POINTER(rlibzfs_new_encryption))]
rlibzfs_property_not_received._fields_ = [("resource", c_char_p), ("property", c_char_p), ("errnum", c_int)]
rlibzfs_receive_summary._fields_ = [("received", POINTER(c_char_p)), ("num_received", c_size_t),
    ("skipped", POINTER(c_char_p)), ("num_skipped", c_size_t),
    ("property_errors", POINTER(rlibzfs_property_not_received)), ("num_property_errors", c_size_t),
    ("not_cleared", POINTER(c_char_p)), ("num_not_cleared", c_size_t), ("not_mounted", POINTER(rlibzfs_error)),
    ("num_not_mounted", c_size_t), ("bytes_read", c_uint64)]
rlibzfs_local_replicate_args._fields_ = [("stream", POINTER(rlibzfs_send_stream)),
    ("resumed", POINTER(rlibzfs_resume_stream)), ("target", c_char_p), ("force", c_bool), ("resumable", c_bool),
    ("no_mount", c_bool), ("origin", c_char_p), ("props", POINTER(rlibzfs_new_prop)), ("num_props", c_size_t),
    ("exclude", POINTER(c_char_p)), ("num_exclude", c_size_t), ("encryption", POINTER(rlibzfs_new_encryption)),
    ("progress", POINTER(rlibzfs_send_progress)), ("cancel", POINTER(rlibzfs_replication_cancel)),
    ("pipe_size", c_size_t)]
