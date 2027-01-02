# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Sending and receiving through descriptors."""

from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
import errno
import os
from pathlib import Path
from typing import BinaryIO

from helpers import MIB, refused, write
import pytest

from truenas_rlibzfs import (
    Code,
    ReceiveSummary,
    ResumeStream,
    SendProgress,
    SendStream,
    SnapshotTree,
    Source,
    Type,
    Zfs,
)


@pytest.fixture
def source(zfs: Zfs, fs: str, mounted: Path) -> tuple[str, list[bytes]]:
    """A filesystem with the snapshots `a`, `b` and `c`, and what its file `data` had in each."""
    name, contents = f"{fs}/source", []
    zfs.set_resource_properties(resource=fs, props={"atime": "off"})
    zfs.create_resource(name=name, mount=True, props={"org:x": "y", "recordsize": MIB})
    for snapshot in ("a", "b", "c"):
        contents.append(write(mounted / "source", 4 * MIB))
        zfs.create_snapshots(snapshots=f"{name}@{snapshot}")
    return name, contents


def send(zfs: Zfs, file: Path, stream: SendStream | ResumeStream) -> int:
    """Sends into a file and returns its size."""
    with file.open("wb") as out:
        if isinstance(stream, SendStream):
            zfs.send(stream=stream, output=out.fileno())
        else:
            zfs.resume_send(stream=stream, output=out.fileno())
    return file.stat().st_size


def receive(
    zfs: Zfs, file: Path, target: str, *, force: bool = False, resumable: bool = False, no_mount: bool = False
) -> ReceiveSummary:
    with file.open("rb") as stream:
        return zfs.receive(target=target, input=stream.fileno(), force=force, resumable=resumable, no_mount=no_mount)


def truncate(file: Path, size: int) -> Path:
    os.truncate(file, size)
    return file


def resume_token(zfs: Zfs, name: str) -> str:
    token = zfs.resource(name=name, props=["receive_resume_token"]).props["receive_resume_token"].text
    assert token
    return token


def test_full_and_incremental_streams(
    zfs: Zfs, fs: str, mounted: Path, source: tuple[str, list[bytes]], tmp_path: Path
) -> None:
    (name, contents), target, file = source, f"{fs}/target", tmp_path / "stream"
    full = SendStream(snapshot=f"{name}@a")
    size = send(zfs, file, full)
    assert size > 4 * MIB
    assert abs(zfs.estimate_send_size(full) - size) < size // 10
    summary = receive(zfs, file, target)
    assert (summary.received, summary.skipped) == ((f"{target}@a",), ())
    assert (summary.property_errors, summary.not_cleared, summary.not_mounted) == ((), (), ())
    assert 0 < summary.bytes_read <= size
    assert (mounted / "target" / "data").read_bytes() == contents[0]

    changed = zfs.create_snapshots(snapshots=f"{name}@d")
    small = SendStream(snapshot=changed[0], from_name=f"{name}@c")
    assert send(zfs, file, small) < size // 10
    assert zfs.estimate_send_size(small) < size // 10
    send(zfs, file, SendStream(snapshot=f"{name}@c", from_name=f"{name}@a", intermediates=True))
    assert receive(zfs, file, target).received == (f"{target}@b", f"{target}@c")
    assert (mounted / "target" / "data").read_bytes() == contents[2]
    assert receive(zfs, file, target).skipped == (f"{target}@b", f"{target}@c")


def test_what_cannot_be_sent(zfs: Zfs, fs: str, source: tuple[str, list[bytes]]) -> None:
    name, _ = source
    with open(os.devnull, "wb") as out:
        with refused(code=Code.REPLICATION_MISSING_SNAPSHOT, errnum=errno.ENOENT):
            zfs.send(stream=SendStream(snapshot=f"{name}@nosuch"), output=out.fileno())
        with refused(code=Code.REPLICATION_NO_INCREMENTAL_SOURCE):
            zfs.send(stream=SendStream(snapshot=f"{name}@b", from_name=f"{name}@nosuch"), output=out.fileno())
        with refused(code=Code.REPLICATION_NOT_EARLIER):
            zfs.send(stream=SendStream(snapshot=f"{name}@a", from_name=f"{name}@b"), output=out.fileno())
        with refused(code=Code.REPLICATION_INTERMEDIATES_NEED_FROM):
            zfs.send(stream=SendStream(snapshot=f"{name}@b", intermediates=True), output=out.fileno())
        with refused(code=Code.RESOURCE_BAD_NAME):
            zfs.send(stream=SendStream(snapshot=name), output=out.fileno())
        zfs.create_resource(name=f"{fs}/other")
        for snapshot in (f"{fs}/other@x", f"{name}@d"):
            zfs.create_snapshots(snapshots=snapshot)
        foreign = SendStream(snapshot=f"{name}@d", from_name=f"{fs}/other@x")
        with refused(code=Code.REPLICATION_NOT_EARLIER):
            zfs.send(stream=foreign, output=out.fileno())
        with refused(code=Code.REPLICATION_NOT_SAME_FILESYSTEM):
            zfs.send(stream=replace(foreign, intermediates=True), output=out.fileno())
    with refused(code=Code.CALL_ARGUMENT):
        zfs.send(stream=SendStream(snapshot=f"{name}@a"), output=-1)
    with refused(code=Code.REPLICATION_MISSING_SNAPSHOT, errnum=errno.ENOENT):
        zfs.estimate_send_size(SendStream(snapshot=f"{name}@nosuch"))


def test_flags_of_a_stream(zfs: Zfs, fs: str, source: tuple[str, list[bytes]], tmp_path: Path) -> None:
    name, _ = source
    plain, large = tmp_path / "plain", tmp_path / "large"
    send(zfs, plain, SendStream(snapshot=f"{name}@a"))
    send(zfs, large, SendStream(snapshot=f"{name}@a", large_blocks=True, embed_data=True, compressed=True))
    assert large.stat().st_size < plain.stat().st_size
    receive(zfs, plain, f"{fs}/plain")
    assert "org:x" not in zfs.resource(name=f"{fs}/plain", user_props=True).props
    send(zfs, plain, SendStream(snapshot=f"{name}@a", properties=True))
    receive(zfs, plain, f"{fs}/props")
    prop = zfs.resource(name=f"{fs}/props", user_props=True).props["org:x"]
    assert (prop.text, prop.source) == ("y", Source.RECEIVED)


def test_estimate_of_a_compressed_stream(zfs: Zfs, mounted: Path, source: tuple[str, list[bytes]]) -> None:
    name, _ = source
    (mounted / "source" / "text").write_bytes(b"text" * MIB)
    zfs.create_snapshots(snapshots=f"{name}@d")
    plain = SendStream(snapshot=f"{name}@d", from_name=f"{name}@c")
    compressed = replace(plain, compressed=True)
    assert zfs.estimate_send_size(compressed) < zfs.estimate_send_size(plain) // 4


def test_properties_that_are_not_those_of_the_stream(
    zfs: Zfs, fs: str, source: tuple[str, list[bytes]], tmp_path: Path
) -> None:
    (name, _), target, file = source, f"{fs}/target", tmp_path / "stream"
    send(zfs, file, SendStream(snapshot=f"{name}@a", properties=True))
    with file.open("rb") as stream:
        zfs.receive(target=target, input=stream.fileno(), props={"org:x": "z"}, exclude=["recordsize"])
    props = zfs.resource(name=target, props=["recordsize"], user_props=True).props
    assert (props["org:x"].text, props["org:x"].source) == ("z", Source.LOCAL)
    assert props["recordsize"].number == 128 * 1024


def test_receiving_from_no_descriptor(zfs: Zfs, fs: str) -> None:
    with refused(code=Code.CALL_ARGUMENT, subject="input"):
        zfs.receive(target=f"{fs}/target", input=-1)


def test_tree(zfs: Zfs, fs: str, mounted: Path, tmp_path: Path) -> None:
    zfs.create_resource(name=f"{fs}/source/child", parents=True, mount=True)
    zfs.create_resource(name=f"{fs}/source/volume", kind=Type.VOLUME, size=MIB)
    data = write(mounted / "source" / "child", 1000)
    zfs.create_snapshots(snapshots=SnapshotTree(resource=f"{fs}/source", name="a"))
    send(zfs, tmp_path / "stream", SendStream(snapshot=f"{fs}/source@a", replicate=True))
    received = receive(zfs, tmp_path / "stream", f"{fs}/target").received
    assert sorted(received) == [f"{fs}/target/child@a", f"{fs}/target/volume@a", f"{fs}/target@a"]
    assert (mounted / "target" / "child" / "data").read_bytes() == data


def test_receiving_over_changes(
    zfs: Zfs, fs: str, mounted: Path, source: tuple[str, list[bytes]], tmp_path: Path
) -> None:
    (name, contents), target, file = source, f"{fs}/target", tmp_path / "stream"
    send(zfs, file, SendStream(snapshot=f"{name}@a"))
    receive(zfs, file, target)
    with refused(code=Code.REPLICATION_NEEDS_FORCE):
        receive(zfs, file, target)
    write(mounted / "target", 1000)
    send(zfs, file, SendStream(snapshot=f"{name}@b", from_name=f"{name}@a"))
    with refused(code=Code.REPLICATION_MODIFIED):
        receive(zfs, file, target)
    receive(zfs, file, target, force=True)
    assert (mounted / "target" / "data").read_bytes() == contents[1]
    with refused(code=Code.REPLICATION_NO_DESTINATION):
        receive(zfs, file, f"{fs}/nosuch")
    send(zfs, file, SendStream(snapshot=f"{name}@a"))
    with refused(code=Code.REPLICATION_NO_PARENT):
        receive(zfs, file, f"{fs}/nosuch/target")


def test_mounting_what_is_received(zfs: Zfs, fs: str, source: tuple[str, list[bytes]], tmp_path: Path) -> None:
    name, _ = source
    send(zfs, tmp_path / "stream", SendStream(snapshot=f"{name}@a"))
    receive(zfs, tmp_path / "stream", f"{fs}/target", no_mount=True)
    assert zfs.resource(name=f"{fs}/target", mount_point=True).mount_point is None


@pytest.mark.parametrize("incremental", [False, True])
def test_resuming(
    zfs: Zfs, fs: str, mounted: Path, source: tuple[str, list[bytes]], tmp_path: Path, incremental: bool
) -> None:
    (name, contents), target, file = source, f"{fs}/target", tmp_path / "stream"
    stream = SendStream(snapshot=f"{name}@a")
    if incremental:
        send(zfs, file, stream)
        receive(zfs, file, target)
        stream = SendStream(snapshot=f"{name}@b", from_name=f"{name}@a")
    size = send(zfs, file, stream)
    with refused(code=Code.REPLICATION_TRUNCATED):
        receive(zfs, truncate(file, size * 3 // 4), target, resumable=True)
    rest = ResumeStream(token=resume_token(zfs, target))
    assert send(zfs, file, rest) < size * 3 // 4
    wanted = f"{target}@{'b' if incremental else 'a'}"
    assert receive(zfs, file, target, resumable=True).received == (wanted,)
    zfs.mount_resource(resource=target)
    assert (mounted / "target" / "data").read_bytes() == contents[incremental]
    for token in ("1-abc", ""):
        with refused(code=Code.REPLICATION_BAD_RESUME_TOKEN):
            zfs.resume_send(stream=ResumeStream(token=token), output=1)


def abort(zfs: Zfs, name: str) -> None:
    zfs.abort_resumable_receive(name)


def destroy(zfs: Zfs, name: str) -> None:
    zfs.destroy_resource(resource=name, recursive=True, unmount=True)


@pytest.mark.parametrize("discard", [abort, destroy])
def test_discarding_what_a_receive_kept(
    zfs: Zfs, fs: str, source: tuple[str, list[bytes]], tmp_path: Path, discard: Callable[[Zfs, str], None]
) -> None:
    (name, _), target, file = source, f"{fs}/target", tmp_path / "stream"
    send(zfs, file, SendStream(snapshot=f"{name}@a"))
    receive(zfs, file, target)
    size = send(zfs, file, SendStream(snapshot=f"{name}@b", from_name=f"{name}@a"))
    with refused(code=Code.REPLICATION_TRUNCATED):
        receive(zfs, truncate(file, size * 3 // 4), target, resumable=True)
    assert resume_token(zfs, target) and zfs.resource_exists(f"{target}/%recv")
    discard(zfs, target)
    assert not zfs.resource_exists(f"{target}/%recv")
    assert zfs.resource_exists(target) == (discard is abort)


def read_part(stream: BinaryIO, size: int) -> None:
    while size > 0 and (data := stream.read(min(size, MIB))):
        size -= len(data)


def test_progress(zfs: Zfs, source: tuple[str, list[bytes]]) -> None:
    name, _ = source
    progress = SendProgress()
    assert zfs.send_status(progress) is None
    reader, writer = os.pipe()
    stream = SendStream(snapshot=f"{name}@c", from_name=f"{name}@a", intermediates=True)
    with ThreadPoolExecutor(1) as executor, os.fdopen(reader, "rb") as out:
        sending = executor.submit(zfs.send, stream=stream, output=writer, progress=progress)
        sending.add_done_callback(lambda _: os.close(writer))
        read_part(out, 1000)
        first = zfs.send_status(progress)
        read_part(out, MIB // 2)
        second = zfs.send_status(progress)
        while out.read(MIB):
            pass
        sending.result()
    assert first is not None and second is not None
    assert (first.snapshot, first.from_name) == (f"{name}@b", f"{name}@a")
    assert (first.stream_index, first.stream_count) == (0, 2)
    assert first.estimate is not None and first.estimate > 4 * MIB
    assert 0 < first.bytes < second.bytes < 4 * MIB
    assert zfs.send_status(progress) is None
