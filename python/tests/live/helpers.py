# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""What the live tests share."""

from __future__ import annotations

from collections.abc import Iterable, Iterator
from contextlib import contextmanager
import errno
import itertools
import os
from pathlib import Path
import re
import subprocess
from typing import Any

import pytest

from truenas_rlibzfs import Code, NewDevice, NewVdev, Pool, Vdev, VdevClass, VdevLayout, Zfs, ZfsError

MIB = 1 << 20
_NUMBERS = itertools.count()


def run(*command: str) -> str:
    """Runs a command and returns what it prints."""
    return subprocess.run(command, check=True, stdout=subprocess.PIPE, text=True).stdout


def settle() -> None:
    """Waits for udev, which opens each new volume for a moment and keeps it busy."""
    run("udevadm", "settle")


def unique(prefix: str) -> str:
    """A name that no other test uses, even one that runs at the same time."""
    return f"{prefix}-{os.getpid()}-{next(_NUMBERS)}"


@contextmanager
def refused(
    *, code: Code = Code.KERNEL_FAILED, errnum: int | None = None, subject: str | None = None
) -> Iterator[None]:
    """Checks that a call fails for this reason."""
    with pytest.raises(ZfsError) as caught:
        yield
    error = caught.value
    assert error.code == code, error
    assert errnum in (None, error.errno), error
    assert subject in (None, error.subject), error


@contextmanager
def inject(*args: str) -> Iterator[None]:
    """Has the kernel fail or delay I/O as `zinject` is told to."""
    handler = re.search(r"Added handler (\d+)", run("zinject", *args))
    assert handler
    try:
        yield
    finally:
        run("zinject", "-c", handler[1])


class Pools:
    """Creates pools on files and destroys them when the tests are done with them."""

    def __init__(self, directory: Path) -> None:
        self.directory = directory
        self.zfs = Zfs()
        self.names: list[str] = []

    def files(self, count: int, size: int = 128 * MIB) -> list[NewDevice]:
        """Makes sparse files to use as devices."""
        paths = [self.directory / f"disk{next(_NUMBERS)}" for _ in range(count)]
        for path in paths:
            with path.open("xb") as file:
                file.truncate(size)
        return [NewDevice(path=str(path), is_file=True) for path in paths]

    def vdevs(self, layout: str) -> dict[str, Any]:
        """The arguments that give a pool the vdevs of a layout such as `mirror:2 mirror:2 log device:1`. The number is
        that of the devices.
        """
        out: dict[str, Any] = {}
        group = "storage"
        for word in layout.split():
            kind, _, count = word.partition(":")
            if not count:
                group = kind
            elif group in ("cache", "spares"):
                out.setdefault(group, []).extend(self.files(int(count)))
            else:
                vdev = NewVdev(layout=VdevLayout[kind.upper()], devices=self.files(int(count)))
                out.setdefault(group, []).append(vdev)
        return out

    def create(self, layout: str = "device:1", **options: Any) -> str:
        """Creates a pool with the vdevs of a layout and returns its name. Its filesystems mount beneath `root`."""
        name = unique("pytest")
        options = self.vdevs(layout) | options
        options["props"] = {"altroot": str(self.root)} | options.get("props", {})
        self.zfs.create_pool(name=name, **options)
        self.names.append(name)
        return name

    def create_with_lost_file(self) -> tuple[str, Path]:
        """Creates a pool whose error log has one file, and returns its name and the file."""
        name = self.create(mount=True)
        file = self.root / name / "data"
        write(file.parent, 4096)
        self.zfs.sync_pool(name)
        with inject("-t", "data", "-e", "checksum", "-f", "100", "-am", str(file)), pytest.raises(OSError) as caught:
            file.read_bytes()
        assert caught.value.errno == errno.EIO
        self.zfs.sync_pool(name)
        return name, file

    @property
    def root(self) -> Path:
        return self.directory / "root"

    def destroy(self) -> None:
        settle()
        for name in self.names:
            if self.zfs.pool_exists(name):
                self.zfs.destroy_pool(name=name, unmount=True)


def layout(pool: Pool) -> str:
    """The layout of a pool, in the words of `Pools.vdevs()`."""
    groups: dict[VdevClass, list[Vdev]] = {}
    for vdev in itertools.chain(pool.vdevs, pool.l2cache, pool.spares):
        groups.setdefault(vdev.vdev_class, []).append(vdev)
    words = [describe(groups.pop(VdevClass.STORAGE, []))]
    for vdev_class, vdevs in sorted(groups.items()):
        words += [{VdevClass.SPARE: "spares"}.get(vdev_class, vdev_class.name.lower()), describe(vdevs)]
    return " ".join(words)


def describe(vdevs: Iterable[Vdev]) -> str:
    return " ".join(
        "device:1" if vdev.type_name == "file" else f"{vdev.type_name}:{len(vdev.children)}" for vdev in vdevs
    )


def paths(vdevs: Iterable[Vdev]) -> list[str]:
    """The paths of the devices beneath vdevs."""
    return [path for vdev in vdevs for path in ([vdev.path] if vdev.path else paths(vdev.children))]


def leaf(pool: Pool, path: str) -> Vdev:
    """The device of a pool that has the path."""

    def find(vdevs: Iterable[Vdev]) -> Iterator[Vdev]:
        for vdev in vdevs:
            if vdev.path == path:
                yield vdev
            yield from find(vdev.children)

    return next(find((*pool.vdevs, *pool.spares, *pool.l2cache)))


def write(directory: Path, size: int, name: str = "data") -> bytes:
    """Writes random data into a file and returns it."""
    data = os.urandom(size)
    (directory / name).write_bytes(data)
    return data
