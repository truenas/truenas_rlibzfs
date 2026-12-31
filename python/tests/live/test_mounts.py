# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Mounts, those that others change meanwhile included."""

import errno
import os
from pathlib import Path
import subprocess
import threading
import time

from helpers import refused, run, write
import pytest

from truenas_rlibzfs import Code, MountOptions, MountXattr, Source, Zfs


def mount_point(zfs: Zfs, name: str) -> str | None:
    return zfs.resource(name=name, mount_point=True).mount_point


def kernel_mounts() -> dict[str, str]:
    """Where the kernel has each ZFS filesystem mounted."""
    lines = Path("/proc/self/mounts").read_text().splitlines()
    return {name: path for name, path, kind, *_ in map(str.split, lines) if kind == "zfs"}


@pytest.fixture
def children(zfs: Zfs, fs: str, mounted: Path) -> list[str]:
    """Mounted filesystems beneath that of the test."""
    names = [f"{fs}/{number}" for number in range(4)]
    for name in names:
        zfs.create_resource(name=name, mount=True)
    return names


def test_mounting(zfs: Zfs, fs: str, mounted: Path) -> None:
    data = write(mounted, 1000)
    assert zfs.unmount_resource(resource=fs) == (fs,)
    assert mount_point(zfs, fs) is None and fs not in kernel_mounts()
    assert zfs.unmount_resource(resource=fs) == ()
    assert zfs.mount_resource(resource=fs) == (fs,)
    assert mount_point(zfs, fs) == str(mounted) == kernel_mounts()[fs]
    assert (mounted / "data").read_bytes() == data
    assert zfs.mount_resource(resource=fs) == ()
    with refused(errnum=errno.ENOENT):
        zfs.mount_resource(resource=f"{fs}/nosuch")


def test_filesystem_that_is_not_mounted_by_itself(zfs: Zfs, fs: str, tmp_path: Path) -> None:
    name = f"{fs}/new"
    zfs.create_resource(name=name, props={"mountpoint": "legacy"}, mount=True)
    assert mount_point(zfs, name) is None
    with refused(code=Code.MOUNT_NO_MOUNTPOINT):
        zfs.mount_resource(resource=name)
    zfs.mount_resource(resource=name, mount_point=str(tmp_path))
    assert mount_point(zfs, name) == str(tmp_path)
    with refused(code=Code.MOUNT_NOT_MOUNTED_AT):
        zfs.unmount_resource(resource=name, mount_point="/nosuch")
    assert zfs.unmount_resource(resource=name, mount_point=str(tmp_path)) == (name,)

    zfs.set_resource_properties(resource=name, props={"canmount": "off"})
    zfs.inherit_resource_property(resource=name, property="mountpoint")
    with refused(code=Code.MOUNT_CANMOUNT_OFF):
        zfs.mount_resource(resource=name)
    zfs.mount_resource(resource=name, force=True)
    assert mount_point(zfs, name) is not None


@pytest.mark.parametrize(
    ("options", "prop", "value", "flag"),
    [
        (MountOptions(atime=False), "atime", "off", os.ST_NOATIME),
        (MountOptions(relatime=True), "relatime", "on", os.ST_RELATIME),
        (MountOptions(devices=False), "devices", "off", os.ST_NODEV),
        (MountOptions(exec=False), "exec", "off", os.ST_NOEXEC),
        (MountOptions(readonly=True), "readonly", "on", os.ST_RDONLY),
        (MountOptions(setuid=False), "setuid", "off", os.ST_NOSUID),
        (MountOptions(xattr=MountXattr.OFF), "xattr", "off", 0),
    ],
)
def test_mount_option(
    zfs: Zfs, fs: str, mounted: Path, options: MountOptions, prop: str, value: str, flag: int
) -> None:
    zfs.set_resource_properties(resource=fs, props={prop: "off" if value == "on" else "on"})
    before = zfs.resource(name=fs, props=[prop]).props[prop]
    assert before.text != value and not os.statvfs(mounted).f_flag & flag
    zfs.unmount_resource(resource=fs)
    zfs.mount_resource(resource=fs, options=options)
    assert os.statvfs(mounted).f_flag & flag == flag
    shown = zfs.resource(name=fs, props=[prop]).props[prop]
    assert (shown.text, shown.source) == (value, Source.TEMPORARY)


def test_property_changes_a_mount(zfs: Zfs, fs: str, mounted: Path) -> None:
    zfs.set_resource_properties(resource=fs, props={"readonly": "on", "exec": "off"})
    assert os.statvfs(mounted).f_flag & (os.ST_RDONLY | os.ST_NOEXEC) == os.ST_RDONLY | os.ST_NOEXEC
    zfs.inherit_resource_property(resource=fs, property="readonly")
    assert os.statvfs(mounted).f_flag & (os.ST_RDONLY | os.ST_NOEXEC) == os.ST_NOEXEC


def test_changes_that_others_make(zfs: Zfs, fs: str, children: list[str]) -> None:
    target = children[2]
    where = mount_point(zfs, target)
    assert where is not None
    run("umount", where)
    assert mount_point(zfs, target) is None
    assert [found.name for found in zfs.child_resources(parent=fs, mount_point=True) if not found.mount_point] == [
        target
    ]
    run("mount", "-t", "zfs", "-o", "zfsutil", target, where)
    assert mount_point(zfs, target) == where

    run("mount", "-i", "-o", "remount,ro", where)
    shown = zfs.resource(name=target, props=["readonly"]).props["readonly"]
    assert (shown.text, shown.source) == ("on", Source.TEMPORARY)
    run("mount", "-i", "-o", "remount,rw", where)
    shown = zfs.resource(name=target, props=["readonly"]).props["readonly"]
    assert (shown.text, shown.source) == ("off", Source.DEFAULT)


def test_changes_during_a_listing(zfs: Zfs, fs: str, children: list[str]) -> None:
    seen = {}
    for found in zfs.child_resources(parent=fs, mount_point=True):
        where = found.mount_point
        assert where is not None
        zfs.unmount_resource(resource=found.name)
        assert mount_point(zfs, found.name) is None
        zfs.mount_resource(resource=found.name)
        seen[found.name] = mount_point(zfs, found.name)
        for inner in zfs.child_resources(parent=fs, mount_point=True):
            assert inner.mount_point == kernel_mounts()[inner.name]
    assert seen == {name: kernel_mounts()[name] for name in children}

    listing = zfs.child_resources(parent=fs, mount_point=True)
    next(listing)
    zfs.unmount_resource(resource=children[3])
    assert mount_point(zfs, children[3]) is None
    del listing
    assert mount_point(zfs, children[3]) is None


def test_threads_while_mounts_change(zfs: Zfs, fs: str, children: list[str]) -> None:
    stop = time.monotonic() + 2
    *steady, target = children
    expected = {name: kernel_mounts()[name] for name in children}
    errors: list[BaseException] = []

    def read() -> None:
        try:
            while time.monotonic() < stop:
                found = {found.name: found.mount_point for found in zfs.child_resources(parent=fs, mount_point=True)}
                assert found.keys() == set(children)
                assert found.pop(target) in (None, expected[target])
                assert found == {name: expected[name] for name in steady}
        except BaseException as error:
            errors.append(error)

    readers = [threading.Thread(target=read) for _ in range(4)]
    for reader in readers:
        reader.start()
    while time.monotonic() < stop:
        subprocess.run(["zfs", "unmount", target], stderr=subprocess.DEVNULL)
        subprocess.run(["zfs", "mount", target], stderr=subprocess.DEVNULL)
    for reader in readers:
        reader.join()
    assert errors == []


def test_children_follow(zfs: Zfs, fs: str, mounted: Path, children: list[str], tmp_path: Path) -> None:
    def at(parent: Path) -> dict[str, str]:
        return {fs: str(parent)} | {name: str(parent / name.rpartition("/")[2]) for name in children}

    def mounts() -> dict[str, str]:
        return {name: path for name, path in kernel_mounts().items() if name.startswith(fs)}

    assert mounts() == at(mounted)
    assert set(zfs.unmount_resource(resource=fs, recursive=True)) == {fs, *children}
    assert mounts() == {}
    assert set(zfs.mount_resource(resource=fs, recursive=True)) == {fs, *children}
    assert mounts() == at(mounted)

    altroot = Path(str(mounted).removesuffix(f"/{fs}"))
    zfs.set_resource_properties(resource=fs, props={"mountpoint": "/elsewhere"})
    assert mounts() == at(altroot / "elsewhere")
    zfs.inherit_resource_property(resource=fs, property="mountpoint")
    assert mounts() == at(mounted)
    zfs.set_resource_properties(resource=fs, props={"mountpoint": "/other"}, no_remount=True)
    assert mounts() == at(mounted)


def test_busy_mount(zfs: Zfs, fs: str, mounted: Path) -> None:
    data = write(mounted, 1000)
    with (mounted / "data").open("rb") as file:
        with refused(code=Code.MOUNT_UNMOUNT_FAILED, errnum=errno.EBUSY):
            zfs.unmount_resource(resource=fs)
        zfs.unmount_resource(resource=fs, lazy=True)
        assert not (mounted / "data").exists()
        assert file.read() == data


def test_snapshot(zfs: Zfs, fs: str, mounted: Path, tmp_path: Path) -> None:
    data = write(mounted, 1000)
    zfs.create_snapshots(snapshots=f"{fs}@a")
    write(mounted, 1000)
    zfs.mount_resource(resource=f"{fs}@a", mount_point=str(tmp_path))
    assert mount_point(zfs, f"{fs}@a") == str(tmp_path)
    assert (tmp_path / "data").read_bytes() == data
    assert zfs.unmount_resource(resource=f"{fs}@a") == (f"{fs}@a",)
