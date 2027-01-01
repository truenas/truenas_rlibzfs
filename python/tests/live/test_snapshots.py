# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Snapshots, holds, clones and rollbacks."""

from collections.abc import Iterable
import errno
from pathlib import Path
import time

from helpers import Pools, refused, unique, write
import pytest

from truenas_rlibzfs import (
    AllSnapshots,
    Code,
    Resource,
    SnapshotOrder,
    SnapshotTree,
    Source,
    Type,
    Zfs,
    ZfsError,
)


def names(resources: Iterable[Resource]) -> list[str]:
    return [resource.name for resource in resources]


def snapshot(zfs: Zfs, *snapshots: str) -> None:
    """Takes snapshots one after the other."""
    for name in snapshots:
        zfs.create_snapshots(snapshots=name)


def test_creating(zfs: Zfs, pools: Pools, fs: str) -> None:
    children = [f"{fs}/{number}" for number in range(3)]
    for child in children:
        zfs.create_resource(name=child)
    wanted = tuple(f"{child}@a" for child in children)
    assert zfs.create_snapshots(snapshots=(name for name in wanted), user_props={"org:x": "y"}) == wanted
    txgs = set()
    for name in wanted:
        found = zfs.resource(name=name, props=["type"], user_props=True)
        assert (found.kind, found.props["org:x"].text, found.props["org:x"].source) == (
            Type.SNAPSHOT,
            "y",
            Source.LOCAL,
        )
        txgs.add(found.creation_txg)
    assert len(txgs) == 1

    with pytest.raises(ZfsError) as caught:
        zfs.create_snapshots(snapshots=[f"{children[0]}@b", f"{children[1]}@a"])
    [failure] = caught.value.failures
    assert (caught.value.errno, failure.name, failure.errnum) == (errno.EEXIST, f"{children[1]}@a", errno.EEXIST)
    assert not zfs.resource_exists(f"{children[0]}@b")
    with refused(code=Code.RESOURCE_OTHER_POOL):
        zfs.create_snapshots(snapshots=[f"{fs}@b", f"{pools.create()}@b"])
    with refused(code=Code.KERNEL_ITEMS_FAILED, errnum=errno.ENOENT):
        zfs.create_snapshots(snapshots=f"{fs}/nosuch@a")


def test_creating_beneath_a_filesystem(zfs: Zfs, fs: str) -> None:
    zfs.create_resource(name=f"{fs}/a/b", parents=True)
    zfs.create_resource(name=f"{fs}/c/d", parents=True)
    tree = SnapshotTree(resource=fs, name="s", exclude=(f"{fs}/c",))
    assert sorted(zfs.create_snapshots(snapshots=tree)) == [f"{fs}/a/b@s", f"{fs}/a@s", f"{fs}@s"]
    found = [found for found in zfs.walk_resources(root=fs, snapshots=True) if found.kind == Type.SNAPSHOT]
    assert sorted(names(found)) == [f"{fs}/a/b@s", f"{fs}/a@s", f"{fs}@s"]


def test_listing(zfs: Zfs, fs: str) -> None:
    assert list(zfs.snapshots(resource=fs)) == []
    wanted = [f"{fs}@{name}" for name in ("z", "y", "x", "w")]
    snapshot(zfs, *wanted)
    zfs.create_resource(name=f"{fs}/child")
    snapshot(zfs, f"{fs}/child@z")

    listed = list(zfs.snapshots(resource=fs, order=SnapshotOrder.CREATE_TXG, props=["creation", "createtxg"]))
    assert names(listed) == wanted
    txgs = [found.creation_txg for found in listed]
    assert txgs == sorted(set(txgs)) == [found.props["createtxg"].number for found in listed]
    assert sorted(names(zfs.snapshots(resource=fs))) == sorted(wanted)
    assert sorted(names(zfs.snapshots(resource=fs, min_txg=txgs[1], max_txg=txgs[2]))) == sorted(wanted[1:3])
    assert sorted(names(zfs.snapshots(resource=fs, min_txg=txgs[3]))) == wanted[3:]


def test_destroying(zfs: Zfs, fs: str) -> None:
    zfs.create_resource(name=f"{fs}/child")
    snapshots = [f"{fs}@{number}" for number in range(4)]
    snapshot(zfs, *snapshots, f"{fs}/child@0")
    zfs.hold_snapshots(snapshots=snapshots[1], tag="keep")

    with pytest.raises(ZfsError) as caught:
        zfs.destroy_snapshots(snapshots=[snapshots[0], snapshots[1], f"{fs}@nosuch"])
    [failure] = caught.value.failures
    assert (failure.name, failure.errnum) == (snapshots[1], errno.EBUSY)
    assert zfs.resource_exists(snapshots[0])
    with pytest.raises(ZfsError) as caught:
        zfs.destroy_snapshots(snapshots=snapshots[:2], independently=True)
    assert [failure.name for failure in caught.value.failures] == [snapshots[1]]
    assert not zfs.resource_exists(snapshots[0])

    zfs.destroy_snapshots(snapshots=(name for name in (snapshots[2], f"{fs}@nosuch")))
    assert sorted(names(zfs.snapshots(resource=fs))) == [snapshots[1], snapshots[3]]
    zfs.destroy_snapshots(snapshots=SnapshotTree(resource=fs, name="0"))
    assert list(zfs.snapshots(resource=f"{fs}/child")) == []
    zfs.destroy_snapshots(snapshots=AllSnapshots(resource=fs), release_holds=True)
    assert list(zfs.snapshots(resource=fs)) == []


def test_snapshots_of_two_pools(zfs: Zfs, pool: str, fs: str) -> None:
    snapshots = [f"{fs}@a", f"{pool}x@a"]
    snapshot(zfs, snapshots[0])
    with refused(code=Code.RESOURCE_OTHER_POOL):
        zfs.hold_snapshots(snapshots=snapshots, tag="t")
    assert zfs.snapshot_holds(snapshots[0]) == {}
    zfs.hold_snapshots(snapshots=snapshots[0], tag="t")
    with refused(code=Code.RESOURCE_OTHER_POOL):
        zfs.release_holds(snapshots=snapshots, tag="t")
    assert zfs.snapshot_holds(snapshots[0]).keys() == {"t"}
    zfs.release_holds(snapshots=snapshots[0], tag="t")
    with refused(code=Code.RESOURCE_OTHER_POOL):
        zfs.destroy_snapshots(snapshots=snapshots)
    assert zfs.resource_exists(snapshots[0])


def test_holds(zfs: Zfs, fs: str) -> None:
    held, other, missing = f"{fs}@a", f"{fs}@b", f"{fs}@nosuch"
    snapshot(zfs, held, other)
    start = int(time.time())
    assert zfs.snapshot_holds(held) == {}
    assert zfs.hold_snapshots(snapshots=[held, missing], tag="one") == (missing,)
    assert zfs.hold_snapshots(snapshots=held, tag="two") == ()
    holds = zfs.snapshot_holds(held)
    assert holds.keys() == {"one", "two"}
    assert start - 1 <= min(holds.values()) <= max(holds.values()) <= time.time() + 1
    with refused(code=Code.KERNEL_ITEMS_FAILED, errnum=errno.EEXIST):
        zfs.hold_snapshots(snapshots=held, tag="one")

    zfs.destroy_snapshots(snapshots=held, defer=True)
    zfs.release_holds(snapshots=held, tag="one")
    assert zfs.snapshot_holds(held).keys() == {"two"}
    with refused(code=Code.RESOURCE_NO_SUCH_HOLD):
        zfs.release_holds(snapshots=[held, other], tag="two")
    zfs.release_holds(snapshots=held, tag="two")
    assert not zfs.resource_exists(held)

    for tag in ("one", "two"):
        zfs.hold_snapshots(snapshots=other, tag=tag)
    zfs.release_holds(snapshots=other)
    assert zfs.snapshot_holds(other) == {}
    with refused(code=Code.RESOURCE_TAG_TOO_LONG):
        zfs.hold_snapshots(snapshots=other, tag="t" * 300)


def test_clone(zfs: Zfs, fs: str, mounted: Path) -> None:
    data = write(mounted, 1000)
    snapshot(zfs, f"{fs}@a")
    clone = f"{fs}/clone"
    zfs.clone_snapshot(snapshot=f"{fs}@a", target=clone, props={"atime": "off", "org:x": "y"}, mount=True)
    found = zfs.resource(name=clone, props=["atime", "origin"], user_props=True, mount_point=True)
    assert (found.props["atime"].text, found.props["org:x"].text) == ("off", "y")
    assert (found.props["origin"].text, found.mount_point) == (f"{fs}@a", str(mounted / "clone"))
    assert (mounted / "clone" / "data").read_bytes() == data
    assert zfs.resource(name=f"{fs}@a", props=["clones"]).props["clones"].names == (clone,)
    with refused(code=Code.RESOURCE_EXISTS):
        zfs.clone_snapshot(snapshot=f"{fs}@a", target=clone)
    with refused(code=Code.RESOURCE_NO_PARENT):
        zfs.clone_snapshot(snapshot=f"{fs}@a", target=f"{fs}/a/clone")
    with refused(errnum=errno.ENOENT):
        zfs.clone_snapshot(snapshot=f"{fs}@nosuch", target=f"{fs}/other")


def test_promote(zfs: Zfs, fs: str) -> None:
    source, clone = f"{fs}/source", f"{fs}/clone"
    zfs.create_resource(name=source)
    snapshot(zfs, f"{source}@a", f"{source}@b", f"{source}@c")
    zfs.clone_snapshot(snapshot=f"{source}@b", target=clone)
    with refused(errnum=errno.EINVAL):
        zfs.promote_clone(source)
    zfs.promote_clone(clone)
    assert zfs.resource(name=source, props=["origin"]).props["origin"].text == f"{clone}@b"
    assert "origin" not in zfs.resource(name=clone, props=["origin"]).props
    assert sorted(names(zfs.snapshots(resource=clone))) == [f"{clone}@a", f"{clone}@b"]
    assert names(zfs.snapshots(resource=source)) == [f"{source}@c"]


def test_promoting_over_a_snapshot_of_the_same_name(zfs: Zfs, fs: str) -> None:
    source, clone = f"{fs}/source", f"{fs}/clone"
    zfs.create_resource(name=source)
    snapshot(zfs, f"{source}@a")
    zfs.clone_snapshot(snapshot=f"{source}@a", target=clone)
    snapshot(zfs, f"{clone}@a")
    with pytest.raises(ZfsError) as caught:
        zfs.promote_clone(clone)
    assert caught.value.code == Code.RESOURCE_PROMOTE_CONFLICT
    assert [failure.name for failure in caught.value.failures] == ["a"]


def test_renaming(zfs: Zfs, fs: str) -> None:
    zfs.create_resource(name=f"{fs}/child")
    zfs.create_snapshots(snapshots=SnapshotTree(resource=fs, name="a"))
    zfs.rename_snapshot(snapshot=f"{fs}@a", to=f"{fs}@b")
    assert names(zfs.snapshots(resource=fs)) == [f"{fs}@b"]
    assert names(zfs.snapshots(resource=f"{fs}/child")) == [f"{fs}/child@a"]
    zfs.rename_snapshot(snapshot=f"{fs}@b", to=f"{fs}@a")
    zfs.rename_snapshot(snapshot=f"{fs}@a", to=f"{fs}@c", recursive=True)
    assert zfs.resource_exists(f"{fs}@c") and zfs.resource_exists(f"{fs}/child@c")
    with refused(code=Code.RESOURCE_OTHER_RESOURCE):
        zfs.rename_snapshot(snapshot=f"{fs}@c", to=f"{fs}/child@d")
    snapshot(zfs, f"{fs}@d")
    with refused(errnum=errno.EEXIST):
        zfs.rename_snapshot(snapshot=f"{fs}@c", to=f"{fs}@d")


@pytest.mark.parametrize("no_unmount", [False, True])
def test_renaming_what_is_mounted(zfs: Zfs, fs: str, mounted: Path, no_unmount: bool) -> None:
    snapshot(zfs, f"{fs}@a")
    where = mounted / ".zfs/snapshot/a"
    list(where.iterdir())
    assert zfs.resource(name=f"{fs}@a", mount_point=True).mount_point == str(where)
    zfs.rename_snapshot(snapshot=f"{fs}@a", to=f"{fs}@b", no_unmount=no_unmount)
    assert (zfs.resource(name=f"{fs}@b", mount_point=True).mount_point is not None) == no_unmount


def test_rolling_back(zfs: Zfs, fs: str, mounted: Path) -> None:
    contents = []
    for name in ("a", "b", "c"):
        contents.append(write(mounted, 1000))
        snapshot(zfs, f"{fs}@{name}")
    write(mounted, 1000)
    zfs.rollback_resource(snapshot=f"{fs}@c")
    assert (mounted / "data").read_bytes() == contents[2]
    with refused(errnum=errno.EEXIST):
        zfs.rollback_resource(snapshot=f"{fs}@b")
    zfs.rollback_resource(snapshot=f"{fs}@b", destroy_newer=True)
    assert (mounted / "data").read_bytes() == contents[1]
    assert sorted(names(zfs.snapshots(resource=fs))) == [f"{fs}@a", f"{fs}@b"]

    zfs.clone_snapshot(snapshot=f"{fs}@b", target=f"{fs}/clone")
    with pytest.raises(ZfsError) as caught:
        zfs.rollback_resource(snapshot=f"{fs}@a", destroy_newer=True)
    assert caught.value.errno == errno.EEXIST
    zfs.rollback_resource(snapshot=f"{fs}@a", destroy_clones=True)
    assert (mounted / "data").read_bytes() == contents[0]
    assert names(zfs.walk_resources(root=fs, snapshots=True)) == [fs, f"{fs}@a"]
    with refused(errnum=errno.ENOENT):
        zfs.rollback_resource(snapshot=f"{fs}@nosuch")
    with refused(code=Code.RESOURCE_BAD_NAME):
        zfs.rollback_resource(snapshot=fs)


@pytest.mark.parametrize("rollback", [False, True])
def test_mounted_clone_of_a_snapshot_that_goes(zfs: Zfs, fs: str, mounted: Path, rollback: bool) -> None:
    going = [f"{fs}@b", f"{fs}/clone"]
    snapshot(zfs, f"{fs}@a", going[0])
    zfs.clone_snapshot(snapshot=going[0], target=going[1], mount=True)

    def destroy(unmount: bool) -> None:
        if rollback:
            zfs.rollback_resource(snapshot=f"{fs}@a", destroy_clones=True, unmount=unmount)
        else:
            zfs.destroy_snapshots(snapshots=going[0], clones=True, unmount=unmount)

    with pytest.raises(ZfsError) as caught:
        destroy(unmount=False)
    assert (caught.value.code, caught.value.errno) == (Code.RESOURCE_MOUNTED, errno.EBUSY)
    assert [failure.name for failure in caught.value.failures] == [str(mounted / "clone")]
    assert all(zfs.resource_exists(name) for name in going)
    destroy(unmount=True)
    assert not any(zfs.resource_exists(name) for name in going)


def test_name_that_fits_in_no_snapshot(zfs: Zfs, fs: str) -> None:
    name = unique("s")
    longest = 255 - len(f"{fs}@")
    snapshot(zfs, f"{fs}@{name.ljust(longest, 'x')}")
    for snapshot_name in ("", "a/b", "a@b", "FOO\uf022BAR", "x" * (longest + 1)):
        with refused(code=Code.RESOURCE_BAD_NAME):
            zfs.create_snapshots(snapshots=f"{fs}@{snapshot_name}")
