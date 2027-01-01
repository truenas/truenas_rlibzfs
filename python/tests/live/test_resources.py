# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Creating, reading, changing, renaming, listing and destroying filesystems and volumes."""

import errno
from itertools import islice
from pathlib import Path

from helpers import MIB, Pools, refused, unique, write
import pytest

from truenas_rlibzfs import (
    Code,
    InheritSource,
    PropertySet,
    Source,
    Type,
    Zfs,
    ZfsError,
    property_set_names,
)


def test_filesystem(zfs: Zfs, fs: str) -> None:
    name = f"{fs}/new"
    assert not zfs.resource_exists(name)
    zfs.create_resource(
        name=name, props={"acltype": "nfsv4", "aclmode": "restricted", "recordsize": MIB, "quota": "none", "org:x": "y"}
    )
    found = zfs.resource(
        name=name, props=["acltype", "aclmode", "recordsize", "quota", "atime", "used"], user_props=True
    )
    assert (found.name, found.kind, found.pool_name) == (name, Type.FILESYSTEM, name.partition("/")[0])
    assert found.guid > 0 and found.creation_txg > 0
    props = found.props
    assert (props["acltype"].text, props["aclmode"].text) == ("nfsv4", "restricted")
    assert (props["recordsize"].number, props["recordsize"].source) == (MIB, Source.LOCAL)
    assert (props["quota"].number, props["quota"].source) == (0, Source.LOCAL)
    assert (props["atime"].text, props["atime"].source) == ("on", Source.DEFAULT)
    assert (props["org:x"].text, props["org:x"].source) == ("y", Source.LOCAL)
    assert (props["used"].number or 0) > 0
    with refused(code=Code.RESOURCE_EXISTS, errnum=errno.EEXIST, subject=name):
        zfs.create_resource(name=name)


def test_missing_ancestors(zfs: Zfs, fs: str) -> None:
    name = f"{fs}/a/b/c"
    with refused(code=Code.RESOURCE_NO_PARENT, errnum=errno.ENOENT):
        zfs.create_resource(name=name)
    zfs.create_resource(name=name, parents=True, props={"org:x": "y"})
    [a] = zfs.child_resources(parent=fs, user_props=True)
    assert (a.name, a.props) == (f"{fs}/a", {})


@pytest.mark.parametrize("reservation", ["none", "auto"])
def test_volume(zfs: Zfs, fs: str, reservation: str) -> None:
    name = f"{fs}/vol"
    zfs.create_resource(
        name=name,
        kind=Type.VOLUME,
        size=16 * MIB,
        props={"volblocksize": 65536, "refreservation": reservation},
    )
    names = ["volsize", "volblocksize", "refreservation", "recordsize", "readonly"]
    found = zfs.resource(name=name, props=names)
    assert (found.kind, found.props["volsize"].number, found.props["volblocksize"].number) == (
        Type.VOLUME,
        16 * MIB,
        65536,
    )
    assert "recordsize" not in found.props
    reserved = found.props["refreservation"].number or 0
    assert (reserved == 0) if reservation == "none" else (reserved >= 16 * MIB)

    zfs.set_resource_properties(resource=name, props={"readonly": "on"})
    with refused(code=Code.KERNEL_ITEMS_FAILED, errnum=errno.EROFS):
        zfs.set_resource_properties(resource=name, props={"volsize": 32 * MIB})
    zfs.set_resource_properties(resource=name, props={"volsize": 16 * MIB, "readonly": "off"})
    zfs.set_resource_properties(resource=name, props={"volsize": 32 * MIB})
    found = zfs.resource(name=name, props=names)
    assert (found.props["volsize"].number, found.props["readonly"].text) == (32 * MIB, "off")
    reserved = found.props["refreservation"].number or 0
    assert (reserved == 0) if reservation == "none" else (reserved >= 32 * MIB)


@pytest.mark.parametrize("size", [0, 1000])
def test_volume_of_a_size_that_it_cannot_have(zfs: Zfs, fs: str, size: int) -> None:
    with refused(code=Code.PROPERTY_BAD_VALUE, subject="volsize"):
        zfs.create_resource(name=f"{fs}/vol", kind=Type.VOLUME, size=size)
    assert not zfs.resource_exists(f"{fs}/vol")


@pytest.mark.parametrize(
    ("prop", "value", "code"),
    [
        ("used", 1, Code.PROPERTY_READONLY),
        ("nosuch", "x", Code.PROPERTY_UNKNOWN),
        ("compression", "nosuch", Code.PROPERTY_NO_SUCH_VALUE),
        ("quota", "1M", Code.PROPERTY_NEEDS_NUMBER),
        ("mountpoint", 1, Code.PROPERTY_NEEDS_TEXT),
        ("volsize", MIB, Code.PROPERTY_NOT_FOR_TYPE),
        ("casesensitivity", "insensitive", Code.PROPERTY_CREATION_ONLY),
        ("recordsize", 1000, Code.PROPERTY_BAD_VALUE),
        pytest.param("org:" + "x" * 300, "y", Code.PROPERTY_UNKNOWN, id="long-name"),
        ("org:x", 1, Code.PROPERTY_NEEDS_TEXT),
    ],
)
def test_property_that_cannot_be_set(zfs: Zfs, fs: str, prop: str, value: str | int, code: Code) -> None:
    with refused(code=code, subject=prop):
        zfs.set_resource_properties(resource=fs, props={"atime": "off", prop: value})
    assert zfs.resource(name=fs, props=["atime"]).props["atime"].text == "on"


def test_inheriting(zfs: Zfs, fs: str) -> None:
    child = f"{fs}/child"
    zfs.create_resource(name=child, props={"atime": "off", "org:x": "child", "org:y": "child"})
    zfs.set_resource_properties(resource=fs, props={"compression": "zstd", "org:x": "parent"})

    def read() -> dict[str, tuple[str | None, Source, str | None]]:
        props = zfs.resource(name=child, props=["atime", "compression"], user_props=True).props
        return {name: (prop.text, prop.source, prop.source_name) for name, prop in props.items()}

    assert read() == {
        "atime": ("off", Source.LOCAL, None),
        "compression": ("zstd", Source.INHERITED, fs),
        "org:x": ("child", Source.LOCAL, None),
        "org:y": ("child", Source.LOCAL, None),
    }
    for name in ("atime", "org:x", "org:y"):
        zfs.inherit_resource_property(resource=child, property=name)
    assert read() == {
        "atime": ("on", Source.DEFAULT, None),
        "compression": ("zstd", Source.INHERITED, fs),
        "org:x": ("parent", Source.INHERITED, fs),
    }
    with refused(code=Code.PROPERTY_NOT_INHERITED):
        zfs.inherit_resource_property(resource=child, property="quota", source=InheritSource.PARENT)


@pytest.mark.parametrize("kind", [Type.FILESYSTEM, Type.VOLUME])
def test_property_sets(zfs: Zfs, fs: str, kind: Type) -> None:
    name = f"{fs}/new"
    zfs.create_resource(name=name, kind=kind, size=MIB if kind == Type.VOLUME else 0)
    everything, readonly = {
        Type.FILESYSTEM: (PropertySet.FILESYSTEM, PropertySet.FILESYSTEM_READONLY),
        Type.VOLUME: (PropertySet.VOLUME, PropertySet.VOLUME_READONLY),
    }[kind]
    names = property_set_names(everything)
    found = zfs.resource(name=name, props=names).props
    assert found.keys() <= set(names)
    assert set(property_set_names(readonly)) < set(names)
    assert {"used", "available", "creation", "compression"} <= found.keys()
    for settable in found.keys() - set(property_set_names(readonly)):
        assert found[settable].source in (Source.DEFAULT, Source.INHERITED, Source.LOCAL, Source.NONE)


def test_rename(zfs: Zfs, pools: Pools, fs: str, mounted: Path) -> None:
    data = write(mounted, 1000)
    child = f"{fs}/child"
    zfs.create_resource(name=child, mount=True)
    volume = f"{fs}/vol"
    zfs.create_resource(name=volume, kind=Type.VOLUME, size=MIB)
    new = f"{fs.partition('/')[0]}/{unique('new')}"
    zfs.rename_resource(resource=volume, to=f"{fs}/renamed")
    zfs.rename_resource(resource=fs, to=new)
    try:
        assert not zfs.resource_exists(fs)
        assert {found.name: found.kind for found in zfs.child_resources(parent=new)} == {
            f"{new}/child": Type.FILESYSTEM,
            f"{new}/renamed": Type.VOLUME,
        }
        assert (mounted.with_name(new.partition("/")[2]) / "data").read_bytes() == data
    finally:
        zfs.rename_resource(resource=new, to=fs)

    with refused(code=Code.RESOURCE_OTHER_POOL):
        zfs.rename_resource(resource=child, to=f"{pools.create()}/child")
    with refused(code=Code.RESOURCE_NO_PARENT):
        zfs.rename_resource(resource=child, to=f"{fs}/a/child")
    zfs.rename_resource(resource=child, to=f"{fs}/a/child", parents=True)
    with refused(code=Code.RESOURCE_BENEATH_ITSELF):
        zfs.rename_resource(resource=f"{fs}/a", to=f"{fs}/a/child/a")
    with refused(code=Code.RESOURCE_EXISTS):
        zfs.rename_resource(resource=f"{fs}/a", to=f"{fs}/renamed")


def test_rename_that_leaves_the_mounts(zfs: Zfs, fs: str, mounted: Path) -> None:
    child, new = f"{fs}/child", f"{fs}/new"
    zfs.create_resource(name=child, mount=True)
    with (mounted / "child" / "open").open("w"):
        with refused(code=Code.MOUNT_UNMOUNT_FAILED, errnum=errno.EBUSY):
            zfs.rename_resource(resource=child, to=new)
        zfs.rename_resource(resource=child, to=new, no_unmount=True)
    renamed = zfs.resource(name=new, props=["mountpoint"], mount_point=True)
    assert renamed.mount_point == str(mounted / "child")
    assert renamed.props["mountpoint"].text == str(mounted / "new")


def test_listing(zfs: Zfs, pools: Pools, fs: str) -> None:
    names = [f"{fs}/{name}" for name in ("a", "a/b", "a/b/c", "d")]
    for name in names:
        zfs.create_resource(name=name)
    for snapshot in ("1", "2"):
        zfs.create_snapshots(snapshots=f"{fs}/a@{snapshot}")

    children = {found.name for found in zfs.child_resources(parent=fs)}
    assert children == {f"{fs}/a", f"{fs}/d"}
    assert list(zfs.child_resources(parent=f"{fs}/d")) == []
    walked = [found.name for found in zfs.walk_resources(root=fs)]
    assert walked[0] == fs and sorted(walked) == [fs, *names]
    assert walked.index(f"{fs}/a") < walked.index(f"{fs}/a/b") < walked.index(f"{fs}/a/b/c")
    everything = [found.name for found in zfs.walk_resources(root=fs, snapshots=True)]
    assert sorted(set(everything) - set(walked)) == [f"{fs}/a@1", f"{fs}/a@2"]

    other = pools.create()
    roots = {found.name: found for found in zfs.root_filesystems(props=["used"])}
    assert {other, fs.partition("/")[0]} <= roots.keys()
    assert roots[other].pool_name == other and roots[other].props.keys() == {"used"}
    with refused(errnum=errno.ENOENT):
        list(zfs.walk_resources(root=f"{fs}/nosuch"))


def test_listing_that_ends_early(zfs: Zfs, fs: str) -> None:
    for number in range(8):
        zfs.create_resource(name=f"{fs}/{number}")
    listing = zfs.child_resources(parent=fs)
    assert len(list(islice(listing, 3))) == 3
    for found in zfs.child_resources(parent=fs):
        zfs.destroy_resource(resource=found.name)
    assert len(list(listing)) < 5
    del listing
    assert list(zfs.child_resources(parent=fs)) == []


def test_destroy(zfs: Zfs, fs: str, mounted: Path) -> None:
    zfs.create_resource(name=f"{fs}/a/b", parents=True, mount=True)
    zfs.create_snapshots(snapshots=[f"{fs}/a@1", f"{fs}/a/b@1"])
    zfs.hold_snapshots(snapshots=f"{fs}/a/b@1", tag="keep")
    zfs.clone_snapshot(snapshot=f"{fs}/a/b@1", target=f"{fs}/clone")
    with pytest.raises(ZfsError) as caught:
        zfs.destroy_resource(resource=f"{fs}/a")
    assert (caught.value.code, caught.value.errno) == (Code.RESOURCE_HAS_DEPENDENTS, errno.EEXIST)
    assert {failure.name for failure in caught.value.failures} == {f"{fs}/a/b", f"{fs}/a@1"}
    with refused(code=Code.RESOURCE_HAS_CLONES):
        zfs.destroy_resource(resource=f"{fs}/a", recursive=True)
    with pytest.raises(ZfsError) as caught:
        zfs.destroy_resource(resource=f"{fs}/a", clones=True, release_holds=True)
    assert (caught.value.code, caught.value.errno) == (Code.RESOURCE_MOUNTED, errno.EBUSY)
    assert [failure.name for failure in caught.value.failures] == [str(mounted / "a/b"), str(mounted / "a")]
    assert zfs.resource_exists(f"{fs}/clone") and zfs.snapshot_holds(f"{fs}/a/b@1").keys() == {"keep"}

    with pytest.raises(ZfsError) as caught:
        zfs.destroy_resource(resource=f"{fs}/a", clones=True, unmount=True)
    assert caught.value.code == Code.RESOURCE_NOT_DESTROYED
    [held] = [failure for failure in caught.value.failures if failure.root_cause]
    assert (held.name, held.errnum, held.kind, held.holds) == (f"{fs}/a/b@1", errno.EBUSY, Type.SNAPSHOT, ("keep",))

    zfs.destroy_resource(resource=f"{fs}/a", clones=True, release_holds=True)
    assert list(zfs.walk_resources(root=fs, snapshots=True)) == [zfs.resource(name=fs)]
    with refused(errnum=errno.ENOENT):
        zfs.destroy_resource(resource=f"{fs}/a")


@pytest.mark.parametrize(
    "name", ["", "/", "nosuch/", "nosuch//a", "nosuch/a@b@c", "nosuch/FOO\uf022BAR", "nosuch/" + "a" * 256]
)
def test_name_that_nothing_can_have(zfs: Zfs, name: str) -> None:
    with refused(code=Code.RESOURCE_BAD_NAME, subject=name):
        zfs.resource_exists(name)
    with refused(code=Code.RESOURCE_BAD_NAME, subject=name):
        zfs.resource(name=name)
    with refused(code=Code.RESOURCE_BAD_NAME, subject=name):
        zfs.create_resource(name=name)
