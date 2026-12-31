# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""What a user namespace, such as a container's, sees and may do."""

from collections.abc import Callable, Iterator
from concurrent.futures import ProcessPoolExecutor
import errno
from multiprocessing import get_context
import os
from pathlib import Path

from helpers import Pools, refused, run
import pytest

from truenas_rlibzfs import Code, NewDevice, Zfs


def enter_namespaces() -> None:
    """Moves the process into user and mount namespaces of its own, whose root it is."""
    uid, gid = os.getuid(), os.getgid()
    os.unshare(os.CLONE_NEWUSER | os.CLONE_NEWNS)
    Path("/proc/self/setgroups").write_text("deny")
    Path("/proc/self/uid_map").write_text(f"0 {uid} 1")
    Path("/proc/self/gid_map").write_text(f"0 {gid} 1")


class Namespace:
    """A process in namespaces of its own that calls functions."""

    def __init__(self) -> None:
        self._process = ProcessPoolExecutor(1, mp_context=get_context("spawn"), initializer=enter_namespaces)
        self._file = f"/proc/{self.call(os.getpid)}/ns/user"

    def call[T, **P](self, function: Callable[P, T], *args: P.args, **kwargs: P.kwargs) -> T:
        return self._process.submit(function, *args, **kwargs).result()

    def give(self, filesystem: str) -> None:
        run("zfs", "zone", self._file, filesystem)

    def take(self, filesystem: str) -> None:
        run("zfs", "unzone", self._file, filesystem)

    def close(self) -> None:
        self._process.shutdown()


@pytest.fixture
def namespace() -> Iterator[Namespace]:
    namespace = Namespace()
    yield namespace
    namespace.close()


@pytest.fixture
def tree(zfs: Zfs, fs: str) -> str:
    """The filesystem to give away, among others whose names are alike."""
    for name in ("de", "del", "delX"):
        zfs.create_resource(name=f"{fs}/{name}", props={"zoned": "on"})
    zfs.create_resource(name=f"{fs}/del/child")
    zfs.create_snapshots(snapshots=[f"{fs}/del@s", f"{fs}/delX@s"])
    return f"{fs}/del"


def pools_seen() -> list[str]:
    return [pool.name for pool in Zfs().pools()]


def roots_seen() -> list[str]:
    return [root.name for root in Zfs().root_filesystems()]


def seen_beneath(name: str) -> list[str]:
    return [found.name for found in Zfs().walk_resources(root=name, snapshots=True)]


def exists(name: str) -> bool:
    return Zfs().resource_exists(name)


def create(name: str) -> None:
    Zfs().create_resource(name=name)


def set_property(name: str, prop: str, value: str) -> None:
    Zfs().set_resource_properties(resource=name, props={prop: value})


def snapshot_and_hold(name: str) -> None:
    Zfs().create_snapshots(snapshots=name)
    Zfs().hold_snapshots(snapshots=name, tag="inside")


def destroy_snapshot(name: str) -> None:
    Zfs().destroy_snapshots(snapshots=name)


def create_pool(name: str, path: str) -> None:
    Zfs().create_pool(name=name, storage=[NewDevice(path=path, is_file=True)])


def export_pool(name: str) -> None:
    Zfs().export_pool(name=name)


def destroy_pool(name: str) -> None:
    Zfs().destroy_pool(name)


def test_namespace_that_was_given_nothing(zfs: Zfs, pools: Pools, pool: str, tree: str, namespace: Namespace) -> None:
    assert pool in pools_seen() and pool in roots_seen() and exists(tree)
    assert namespace.call(pools_seen) == namespace.call(roots_seen) == []
    assert not namespace.call(exists, tree) and not namespace.call(exists, pool)
    with refused(errnum=errno.ENOENT):
        namespace.call(seen_beneath, pool)
    [disk] = pools.files(1)
    with refused(errnum=errno.EPERM):
        namespace.call(create_pool, "nosuch", disk.path)
    namespace.call(destroy_snapshot, f"{tree}@s")
    assert zfs.resource_exists(f"{tree}@s")


def test_filesystem_that_was_given(fs: str, pool: str, tree: str, namespace: Namespace) -> None:
    namespace.give(tree)
    assert namespace.call(pools_seen) == namespace.call(roots_seen) == [pool]
    assert namespace.call(seen_beneath, tree) == [tree, f"{tree}@s", f"{tree}/child"]
    assert namespace.call(seen_beneath, pool) == [pool, fs, tree, f"{tree}@s", f"{tree}/child"]
    for name in (f"{fs}/de", f"{fs}/delX", f"{fs}/delX@s"):
        assert not namespace.call(exists, name)
    namespace.take(tree)
    assert namespace.call(pools_seen) == []
    assert not namespace.call(exists, tree)


def test_two_namespaces(tree: str, namespace: Namespace) -> None:
    neighbour = f"{tree}X"
    other = Namespace()
    try:
        namespace.give(tree)
        other.give(neighbour)
        assert (namespace.call(exists, tree), namespace.call(exists, neighbour)) == (True, False)
        assert (other.call(exists, tree), other.call(exists, neighbour)) == (False, True)
    finally:
        other.close()


def test_changes_inside(zfs: Zfs, fs: str, tree: str, namespace: Namespace) -> None:
    namespace.give(tree)
    namespace.call(create, f"{tree}/new")
    assert zfs.resource_exists(f"{tree}/new")
    namespace.call(set_property, tree, "compression", "zstd")
    assert zfs.resource(name=tree, props=["compression"]).props["compression"].text == "zstd"
    namespace.call(snapshot_and_hold, f"{tree}@inside")
    assert zfs.snapshot_holds(f"{tree}@inside").keys() == {"inside"}

    with refused(errnum=errno.EPERM):
        namespace.call(create, f"{fs}/new")
    with refused(code=Code.RESOURCE_NO_PARENT):
        namespace.call(create, f"{fs}/delX/new")
    with refused(code=Code.KERNEL_ITEMS_FAILED, errnum=errno.EPERM):
        namespace.call(set_property, tree, "zoned", "off")
    with refused(code=Code.KERNEL_ITEMS_FAILED, errnum=errno.EPERM):
        namespace.call(set_property, fs, "compression", "zstd")
    namespace.call(destroy_snapshot, f"{fs}/delX@s")
    assert zfs.resource_exists(f"{fs}/delX@s")


def test_pool_of_a_filesystem_that_was_given(zfs: Zfs, pools: Pools, namespace: Namespace) -> None:
    name = pools.create()
    zfs.create_resource(name=f"{name}/del", props={"zoned": "on"})
    namespace.give(f"{name}/del")
    for function in (export_pool, destroy_pool):
        with refused(errnum=errno.EPERM):
            namespace.call(function, name)
    assert zfs.pool_exists(name)
