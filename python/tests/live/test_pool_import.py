# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Exporting, destroying and importing pools."""

from collections.abc import Callable
import errno
from pathlib import Path
import shutil

from helpers import Pools, layout, paths, refused, unique
import pytest

from truenas_rlibzfs import Area, Code, FeatureState, Health, PoolState, PoolStatus, Zfs, ZfsError


@pytest.fixture
def where(pools: Pools) -> list[str]:
    """Where to look for the pools of the test."""
    return [str(pools.directory)]


@pytest.mark.parametrize("by_guid", [False, True])
def test_export_and_import(zfs: Zfs, pools: Pools, where: list[str], by_guid: bool) -> None:
    name = pools.create("mirror:2 cache device:1 spares device:1", props={"comment": "kept"})
    before = zfs.pool(name=name)
    zfs.export_pool(name=name)
    assert not zfs.pool_exists(name)

    [found] = zfs.importable_pools(paths=where)
    assert (found.name, found.guid, found.state) == (name, before.guid, PoolState.EXPORTED)
    assert (found.health, found.status) == (Health.ONLINE, PoolStatus.OK)
    assert paths(found.vdevs) == paths(before.vdevs)
    assert (paths(found.l2cache), paths(found.spares)) == (paths(before.l2cache), paths(before.spares))

    zfs.import_pool(pool=before.guid if by_guid else name, paths=where)
    after = zfs.pool(name=name, props=["comment"])
    assert (after.guid, after.health, layout(after)) == (before.guid, Health.ONLINE, layout(before))
    assert after.props["comment"].text == "kept"
    assert list(zfs.importable_pools(paths=where)) == []


def test_pool_that_is_not_there(zfs: Zfs, pools: Pools, where: list[str]) -> None:
    name = pools.create()
    zfs.export_pool(name=name)
    assert list(zfs.importable_pools(pool="nosuch", paths=where)) == []
    assert [found.name for found in zfs.importable_pools(pool=name, paths=where)] == [name]
    for wanted in ("nosuch", 12345):
        with pytest.raises(ZfsError) as caught:
            zfs.import_pool(pool=wanted, paths=where)
        error = caught.value
        assert (error.errno, error.area, error.subject) == (errno.ENOENT, Area.IMPORT, str(wanted))
    with pytest.raises(ValueError):
        zfs.import_pool(pool=0, paths=where)
    empty = pools.directory / "empty"
    empty.mkdir()
    with refused(code=Code.NONE, errnum=errno.ENOENT):
        zfs.import_pool(pool=name, paths=[str(empty)])
    with refused(code=Code.POOL_NOT_FOUND, errnum=errno.ENOENT):
        zfs.export_pool(name=name)
    with refused(code=Code.POOL_NOT_FOUND, errnum=errno.ENOENT):
        zfs.destroy_pool(name=name)


def test_name_that_several_pools_have(zfs: Zfs, pools: Pools, where: list[str]) -> None:
    name, guids = unique("pytest"), []
    pools.names.append(name)
    for _ in range(2):
        zfs.create_pool(name=name, **pools.vdevs("device:1"))
        guids.append(zfs.pool(name=name).guid)
        zfs.export_pool(name=name)
    with refused(code=Code.NONE, errnum=errno.ENOTUNIQ, subject=name):
        zfs.import_pool(pool=name, paths=where)
    zfs.import_pool(pool=guids[0], paths=where)
    assert zfs.pool(name=name).guid == guids[0]


@pytest.mark.parametrize("temporary", [False, True])
def test_new_name(zfs: Zfs, pools: Pools, where: list[str], temporary: bool) -> None:
    old, new = pools.create(), unique("pytest")
    pools.names.append(new)
    zfs.export_pool(name=old)
    zfs.import_pool(pool=old, paths=where, new_name=new, temporary=temporary)
    assert zfs.pool_exists(new) and not zfs.pool_exists(old)
    zfs.export_pool(name=new)
    assert [found.name for found in zfs.importable_pools(paths=where)] == [old if temporary else new]


def test_properties(zfs: Zfs, pools: Pools, where: list[str]) -> None:
    name = pools.create(mount=True)
    zfs.export_pool(name=name, unmount=True)
    with refused(code=Code.PROPERTY_BAD_VALUE, subject="comment"):
        zfs.import_pool(pool=name, paths=where, props={"readonly": "on", "comment": "x"})
    zfs.import_pool(pool=name, paths=where, props={"altroot": "/elsewhere", "readonly": "on"})
    pool = zfs.pool(name=name, props=["altroot", "readonly"])
    assert (pool.props["altroot"].text, pool.props["readonly"].text) == ("/elsewhere", "on")
    root = zfs.resource(name=name, props=["mountpoint"], mount_point=True)
    assert (root.props["mountpoint"].text, root.mount_point) == (f"/elsewhere/{name}", None)
    with refused(errnum=errno.EROFS):
        zfs.create_resource(name=f"{name}/fs")


def test_features(zfs: Zfs, pools: Pools, where: list[str]) -> None:
    name = pools.create(disabled_features=["edonr", "draid"])
    zfs.export_pool(name=name)
    with refused(code=Code.PROPERTY_UNKNOWN, subject="feature@nosuch"):
        zfs.import_pool(pool=name, paths=where, features=["nosuch"])
    zfs.import_pool(pool=name, paths=where, props={"comment": "x"}, features=["edonr"])
    pool = zfs.pool(name=name, props=["comment"])
    assert (pool.features["edonr"], pool.features["draid"]) == (FeatureState.ENABLED, FeatureState.DISABLED)
    assert pool.props["comment"].text == "x"


def test_destroyed_pool(zfs: Zfs, pools: Pools, where: list[str]) -> None:
    name = pools.create("mirror:2", mount=True)
    zfs.destroy_pool(name=name, unmount=True)
    assert not zfs.pool_exists(name)
    assert list(zfs.importable_pools(paths=where)) == []
    [found] = zfs.importable_pools(paths=where, destroyed=True)
    assert (found.name, found.state) == (name, PoolState.DESTROYED)
    with refused(code=Code.NONE, errnum=errno.ENOENT):
        zfs.import_pool(pool=name, paths=where)
    zfs.import_pool(pool=name, paths=where, destroyed=True)
    assert zfs.pool(name=name).health == Health.ONLINE


def test_cache_file(zfs: Zfs, pools: Pools) -> None:
    file, copy = pools.directory / "cache", pools.directory / "copy"
    name = pools.create(props={"cachefile": str(file)})
    shutil.copyfile(file, copy)
    zfs.export_pool(name=name)
    assert [found.name for found in zfs.importable_pools(cache_file=str(copy))] == [name]
    zfs.import_pool(pool=name, cache_file=str(copy))
    assert zfs.pool_exists(name)


def test_pool_of_another_host(zfs: Zfs, pools: Pools, where: list[str], monkeypatch: pytest.MonkeyPatch) -> None:
    name = pools.create()
    [path] = paths(zfs.pool(name=name).vdevs)
    zfs.sync_pool(name)
    in_use = Path(path).read_bytes()
    zfs.export_pool(name=name)
    Path(path).write_bytes(in_use)
    monkeypatch.setenv("ZFS_HOSTID", "0x1234")
    [found] = zfs.importable_pools(paths=where)
    assert found.status == PoolStatus.HOSTID_MISMATCH
    with refused(code=Code.IMPORT_OTHER_HOST, subject=name):
        zfs.import_pool(pool=name, paths=where)
    zfs.import_pool(pool=name, paths=where, force=True)
    assert zfs.pool(name=name).health == Health.ONLINE


def test_missing_log(zfs: Zfs, pools: Pools, where: list[str]) -> None:
    name = pools.create("mirror:2 log device:1")
    log = paths(zfs.pool(name=name).vdevs)[-1]
    zfs.export_pool(name=name)
    Path(log).unlink()
    with refused(code=Code.IMPORT_MISSING_LOG):
        zfs.import_pool(pool=name, paths=where)
    zfs.import_pool(pool=name, paths=where, allow_missing_log=True)
    assert zfs.pool(name=name).health == Health.DEGRADED


@pytest.mark.parametrize("remove", [Zfs.export_pool, Zfs.destroy_pool])
def test_pool_that_is_mounted(zfs: Zfs, pools: Pools, remove: Callable[..., None]) -> None:
    name = pools.create(mount=True)
    mount_points = [str(pools.root / name / "child"), str(pools.root / name)]
    zfs.create_resource(name=f"{name}/child", mount=True)
    with pytest.raises(ZfsError) as caught:
        remove(zfs, name=name)
    error = caught.value
    assert (error.code, error.errno, error.subject) == (Code.POOL_MOUNTED, errno.EBUSY, name)
    assert [failure.name for failure in error.failures] == mount_points
    assert all(Path(mount_point).is_mount() for mount_point in mount_points)
    remove(zfs, name=name, unmount=True)
    assert not zfs.pool_exists(name)


@pytest.mark.parametrize("remove", [Zfs.export_pool, Zfs.destroy_pool])
def test_pool_that_is_busy(zfs: Zfs, pools: Pools, remove: Callable[..., None]) -> None:
    name = pools.create(mount=True)
    with (pools.root / name / "open").open("w"):
        with refused(code=Code.MOUNT_UNMOUNT_FAILED, errnum=errno.EBUSY):
            remove(zfs, name=name, unmount=True)
        assert zfs.pool_exists(name)
    remove(zfs, name=name, unmount=True)
    assert not zfs.pool_exists(name)
