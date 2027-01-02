# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Replicating from one place on the host to another."""

from concurrent.futures import ThreadPoolExecutor
import errno
import os
from pathlib import Path
import signal

from helpers import MIB, refused, write
import pytest

from truenas_rlibzfs import (
    Code,
    EncryptionInfo,
    KeyFormat,
    NewEncryption,
    NewProps,
    ReplicationCancel,
    ResumeStream,
    SendProgress,
    SendStream,
    SnapshotTree,
    Source,
    Type,
    Zfs,
)

KEY, OTHER_KEY = bytes(range(32)), bytes(32)


def snapshot(zfs: Zfs, name: str) -> SendStream:
    zfs.create_snapshots(snapshots=name)
    return SendStream(snapshot=name)


@pytest.fixture
def source(zfs: Zfs, fs: str) -> str:
    """A mounted filesystem with a file `data`."""
    zfs.set_resource_properties(resource=fs, props={"atime": "off"})
    zfs.create_resource(name=f"{fs}/source", mount=True)
    return f"{fs}/source"


def test_full_and_incremental(zfs: Zfs, fs: str, mounted: Path, source: str) -> None:
    target = f"{fs}/target"
    data = write(mounted / "source", 4 * MIB)
    summary = zfs.local_replicate(stream=snapshot(zfs, f"{source}@a"), target=target)
    assert (summary.received, summary.skipped) == ((f"{target}@a",), ())
    assert (mounted / "target" / "data").read_bytes() == data

    data = write(mounted / "source", 4 * MIB)
    for name in ("b", "c"):
        snapshot(zfs, f"{source}@{name}")
    delta = SendStream(snapshot=f"{source}@c", from_name=f"{source}@a")
    assert zfs.local_replicate(stream=delta, target=target).received == (f"{target}@c",)
    assert (mounted / "target" / "data").read_bytes() == data
    every = SendStream(snapshot=f"{source}@c", from_name=f"{source}@a", intermediates=True)
    zfs.rollback_resource(snapshot=f"{target}@a", destroy_newer=True)
    assert zfs.local_replicate(stream=every, target=target).received == (f"{target}@b", f"{target}@c")
    assert (mounted / "target" / "data").read_bytes() == data


def test_volume(zfs: Zfs, fs: str) -> None:
    source, target = f"{fs}/source", f"{fs}/target"
    zfs.create_resource(name=source, kind=Type.VOLUME, size=MIB)
    zfs.local_replicate(stream=snapshot(zfs, f"{source}@a"), target=target)
    found = zfs.resource(name=target, props=["volsize"])
    assert (found.kind, found.props["volsize"].number) == (Type.VOLUME, MIB)
    for name in ("b", "c"):
        snapshot(zfs, f"{source}@{name}")
    every = SendStream(snapshot=f"{source}@c", from_name=f"{source}@a", intermediates=True)
    assert zfs.local_replicate(stream=every, target=target).received == (f"{target}@b", f"{target}@c")


@pytest.mark.parametrize("option", ["raw", "replicate", "force"])
def test_option_that_changes_nothing(zfs: Zfs, fs: str, mounted: Path, source: str, option: str) -> None:
    data, target = write(mounted / "source", 4 * MIB), f"{fs}/target"
    snapshot(zfs, f"{source}@a")
    stream = SendStream(snapshot=f"{source}@a", raw=option == "raw", replicate=option == "replicate")
    summary = zfs.local_replicate(stream=stream, target=target, force=option == "force")
    assert summary.received == (f"{target}@a",)
    assert (mounted / "target" / "data").read_bytes() == data


def test_properties(zfs: Zfs, fs: str, source: str) -> None:
    target = f"{fs}/target"
    zfs.set_resource_properties(
        resource=source, props={"compression": "zstd", "atime": "on", "org:x": "source", "org:y": "source"}
    )
    snapshot(zfs, f"{source}@a")
    stream = SendStream(snapshot=f"{source}@a", properties=True)

    def replicated(props: NewProps, exclude: tuple[str, ...]) -> dict[str, tuple[str | None, Source]]:
        zfs.local_replicate(stream=stream, target=target, props=props, exclude=exclude)
        found = zfs.resource(name=target, props=["compression", "atime"], user_props=True).props
        zfs.destroy_resource(resource=target, recursive=True, unmount=True)
        return {name: (prop.text, prop.source) for name, prop in found.items()}

    assert replicated({}, ()) == {
        "compression": ("zstd", Source.RECEIVED),
        "atime": ("on", Source.RECEIVED),
        "org:x": ("source", Source.RECEIVED),
        "org:y": ("source", Source.RECEIVED),
    }
    changed = replicated({"compression": "off", "org:x": "target"}, ("atime", "org:y"))
    assert changed["compression"] == ("off", Source.LOCAL)
    assert changed["atime"] == ("off", Source.INHERITED)
    assert changed["org:x"] == ("target", Source.LOCAL)
    assert changed.get("org:y", (None, Source.NONE))[0] != "source"
    with refused(code=Code.CALL_ARGUMENT, subject="exclude"):
        replicated({"compression": "off"}, ("compression",))
    with refused(code=Code.PROPERTY_UNKNOWN):
        replicated({"nosuch": "x"}, ())
    assert not zfs.resource_exists(target)


def test_tree_with_a_clone(zfs: Zfs, fs: str, mounted: Path) -> None:
    source, target = f"{fs}/source", f"{fs}/target"
    zfs.create_resource(name=f"{source}/a", parents=True, mount=True)
    data = write(mounted / "source" / "a", 1000)
    snapshot(zfs, f"{source}/a@origin")
    zfs.clone_snapshot(snapshot=f"{source}/a@origin", target=f"{source}/clone", mount=True)
    zfs.create_snapshots(snapshots=SnapshotTree(resource=source, name="s"))
    zfs.local_replicate(stream=SendStream(snapshot=f"{source}@s", replicate=True), target=target)
    clone = zfs.resource(name=f"{target}/clone", props=["origin"])
    assert clone.props["origin"].text == f"{target}/a@origin"
    assert (mounted / "target" / "clone" / "data").read_bytes() == data


@pytest.mark.parametrize("loaded", [False, True])
def test_encrypted_source(zfs: Zfs, fs: str, mounted: Path, loaded: bool) -> None:
    source, target = f"{fs}/source", f"{fs}/target"
    zfs.create_resource(name=source, encryption=NewEncryption(format=KeyFormat.RAW, key=KEY), mount=True)
    data = write(mounted / "source", 1000)
    snapshot(zfs, f"{source}@a")
    zfs.unmount_resource(resource=source, unload_key=not loaded)
    zfs.local_replicate(stream=SendStream(snapshot=f"{source}@a", raw=True), target=target, no_mount=True)
    info = zfs.resource(name=target, encryption=True).encryption
    assert info is not None and (info.is_root, info.key_loaded) == (True, False)
    zfs.load_encryption_key(resource=target, key=KEY)
    zfs.mount_resource(resource=target)
    assert (mounted / "target" / "data").read_bytes() == data

    plain = SendStream(snapshot=f"{source}@a")
    if not loaded:
        with refused(code=Code.REPLICATION_KEY_NOT_LOADED):
            zfs.local_replicate(stream=plain, target=f"{fs}/plain")
        return
    zfs.local_replicate(stream=plain, target=f"{fs}/plain")
    assert zfs.resource(name=f"{fs}/plain", encryption=True).encryption is None
    zfs.local_replicate(
        stream=plain, target=f"{fs}/other", encryption=NewEncryption(format=KeyFormat.RAW, key=OTHER_KEY)
    )
    assert zfs.check_encryption_key(resource=f"{fs}/other", key=OTHER_KEY)
    assert (mounted / "other" / "data").read_bytes() == data


def test_target_with_a_key_file(zfs: Zfs, fs: str, source: str, tmp_path: Path) -> None:
    target, file = f"{fs}/target", tmp_path / "key"
    file.write_bytes(KEY)
    encryption = NewEncryption(format=KeyFormat.RAW, location=f"file://{file}")
    zfs.local_replicate(stream=snapshot(zfs, f"{source}@a"), target=target, encryption=encryption)
    assert zfs.resource(name=target, encryption=True).encryption == EncryptionInfo(
        encryption_root=target, is_root=True, key_location=encryption.location, key_loaded=True
    )


def test_changed_target(zfs: Zfs, fs: str, mounted: Path, source: str) -> None:
    target = f"{fs}/target"
    zfs.local_replicate(stream=snapshot(zfs, f"{source}@a"), target=target)
    write(mounted / "target", 1000, "other")
    data = write(mounted / "source", 1000)
    snapshot(zfs, f"{source}@b")
    stream = SendStream(snapshot=f"{source}@b", from_name=f"{source}@a")
    with refused(code=Code.REPLICATION_MODIFIED):
        zfs.local_replicate(stream=stream, target=target)
    zfs.local_replicate(stream=stream, target=target, force=True)
    assert (mounted / "target" / "data").read_bytes() == data
    assert not (mounted / "target" / "other").exists()


def test_mounting(zfs: Zfs, fs: str, source: str) -> None:
    stream = snapshot(zfs, f"{source}@a")
    zfs.local_replicate(stream=stream, target=f"{fs}/mounted")
    zfs.local_replicate(stream=stream, target=f"{fs}/left", no_mount=True)
    assert zfs.resource(name=f"{fs}/mounted", mount_point=True).mount_point is not None
    assert zfs.resource(name=f"{fs}/left", mount_point=True).mount_point is None


def test_failures_leave_nothing_behind(zfs: Zfs, fs: str, mounted: Path, source: str) -> None:
    write(mounted / "source", 4 * MIB)
    stream = snapshot(zfs, f"{source}@a")
    zfs.local_replicate(stream=stream, target=f"{fs}/target")
    history = [record.command for record in zfs.pool_history(pool=fs.partition("/")[0])]
    descriptors, threads = len(os.listdir("/proc/self/fd")), len(os.listdir("/proc/self/task"))
    handler = signal.getsignal(signal.SIGPIPE)
    signal.signal(signal.SIGPIPE, signal.SIG_DFL)
    try:
        for _ in range(3):
            with refused(code=Code.REPLICATION_MISSING_SNAPSHOT, errnum=errno.ENOENT):
                zfs.local_replicate(stream=SendStream(snapshot=f"{source}@nosuch"), target=f"{fs}/new")
            with refused(code=Code.REPLICATION_NO_INCREMENTAL_SOURCE):
                zfs.local_replicate(
                    stream=SendStream(snapshot=f"{source}@a", from_name=f"{source}@nosuch"), target=f"{fs}/new"
                )
            with refused(code=Code.REPLICATION_NO_PARENT):
                zfs.local_replicate(stream=stream, target=f"{fs}/nosuch/new")
            with refused(code=Code.REPLICATION_NEEDS_FORCE, errnum=errno.EEXIST):
                zfs.local_replicate(stream=stream, target=f"{fs}/target")
            with refused(code=Code.REPLICATION_HAS_SNAPSHOTS):
                zfs.local_replicate(stream=stream, target=f"{fs}/target", force=True)
    finally:
        signal.signal(signal.SIGPIPE, handler)
    assert len(os.listdir("/proc/self/fd")) <= descriptors
    assert len(os.listdir("/proc/self/task")) <= threads + 1  # The last one can still be on its way out.
    assert not zfs.resource_exists(f"{fs}/new")
    assert [record.command for record in zfs.pool_history(pool=fs.partition("/")[0])] == history


def test_progress_and_other_threads(zfs: Zfs, fs: str, mounted: Path, source: str) -> None:
    size = 32 * MIB
    write(mounted / "source", size)
    stream, progress = snapshot(zfs, f"{source}@a"), SendProgress()
    seen = []
    with ThreadPoolExecutor(1) as executor:
        replication = executor.submit(
            zfs.local_replicate, stream=stream, target=f"{fs}/target", progress=progress, pipe_size=65536
        )
        while not replication.done():
            if status := zfs.send_status(progress):
                seen.append(status)
        replication.result()
    assert len(seen) > 1
    assert {(status.snapshot, status.from_name, status.stream_count) for status in seen} == {(f"{source}@a", None, 1)}
    sent = [status.bytes for status in seen]
    assert sent == sorted(sent) and sent[0] < sent[-1]
    assert seen[-1].estimate is not None and seen[-1].estimate >= size


def test_several_at_once(zfs: Zfs, fs: str, mounted: Path) -> None:
    data = {}
    for number in range(4):
        zfs.create_resource(name=f"{fs}/{number}", mount=True)
        data[number] = write(mounted / str(number), 2 * MIB)
        zfs.create_snapshots(snapshots=f"{fs}/{number}@a")

    def replicate(number: int) -> tuple[str, ...]:
        stream = SendStream(snapshot=f"{fs}/{number}@a")
        return zfs.local_replicate(stream=stream, target=f"{fs}/copy{number}").received

    with ThreadPoolExecutor(4) as executor:
        assert list(executor.map(replicate, range(4))) == [(f"{fs}/copy{number}@a",) for number in range(4)]
    for number in range(4):
        assert (mounted / f"copy{number}" / "data").read_bytes() == data[number]


def test_cancelling_and_resuming(zfs: Zfs, fs: str, mounted: Path, source: str) -> None:
    target = f"{fs}/target"
    data = write(mounted / "source", 32 * MIB)
    stream, cancel, progress = snapshot(zfs, f"{source}@a"), ReplicationCancel(), SendProgress()
    with ThreadPoolExecutor(1) as executor:
        replication = executor.submit(
            zfs.local_replicate,
            stream=stream,
            target=target,
            resumable=True,
            cancel=cancel,
            progress=progress,
            pipe_size=4096,
        )
        while not ((status := zfs.send_status(progress)) and status.bytes > 8 * MIB):
            assert not replication.done()
        cancel.cancel()
        with refused(code=Code.REPLICATION_CANCELLED):
            replication.result()
    with refused(code=Code.REPLICATION_CANCELLED):
        zfs.local_replicate(stream=stream, target=f"{fs}/new", cancel=cancel)

    token = zfs.resource(name=target, props=["receive_resume_token"]).props["receive_resume_token"].text
    assert token
    summary = zfs.local_replicate(stream=ResumeStream(token=token), target=target)
    assert summary.received == (f"{target}@a",) and summary.bytes_read < 32 * MIB
    zfs.mount_resource(resource=target)
    assert (mounted / "target" / "data").read_bytes() == data


def test_origin(zfs: Zfs, fs: str, mounted: Path, source: str) -> None:
    write(mounted / "source", 1000)
    zfs.local_replicate(stream=snapshot(zfs, f"{source}@a"), target=f"{fs}/target")
    data = write(mounted / "source", 1000)
    snapshot(zfs, f"{source}@b")
    zfs.local_replicate(
        stream=SendStream(snapshot=f"{source}@b", from_name=f"{source}@a"),
        target=f"{fs}/clone",
        origin=f"{fs}/target@a",
    )
    assert zfs.resource(name=f"{fs}/clone", props=["origin"]).props["origin"].text == f"{fs}/target@a"
    assert (mounted / "clone" / "data").read_bytes() == data
