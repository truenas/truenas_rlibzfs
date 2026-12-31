# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Changing the vdevs of pools."""

import errno
import mmap
from pathlib import Path

from helpers import MIB, Pools, layout, leaf, paths, refused, run, write
import pytest

from truenas_rlibzfs import (
    Code,
    Health,
    NewDevice,
    PoolStatus,
    ScanFunc,
    ScanState,
    VdevState,
    WaitActivity,
    Zfs,
    clear_vdev_label,
)

# The vdevs of a pool, and some that can be added to it.
ALIKE = [
    ("device:1", "device:1"),
    ("mirror:2", "mirror:2 mirror:2"),
    ("raidz1:3", "raidz1:3"),
    ("raidz2:4", "raidz2:4"),
    ("device:1", "log device:1 special device:1 dedup device:1"),
    ("mirror:2", "mirror:2 log mirror:2 special mirror:2 dedup mirror:3 cache device:1 device:1 spares device:1"),
    ("raidz1:3", "log device:1 special raidz1:3"),
    ("raidz1:3", "special raidz2:4 spares device:1 device:1"),
    ("raidz2:4", "special mirror:2"),
]

# Those that can be added only by force.
UNLIKE = [
    ("device:1", "mirror:2"),
    ("mirror:2", "device:1"),
    ("mirror:2", "raidz1:3"),
    ("mirror:2", "mirror:3"),
    ("mirror:3", "mirror:2"),
    ("mirror:2", "mirror:5"),
    ("raidz1:3", "raidz1:4"),
    ("raidz1:3", "raidz2:4"),
    ("raidz2:4", "raidz1:4"),
    ("raidz1:3", "special device:1"),
    ("mirror:2", "dedup device:1"),
]


@pytest.mark.parametrize(("present", "added"), ALIKE)
def test_add(zfs: Zfs, pools: Pools, present: str, added: str) -> None:
    name = pools.create(present)
    zfs.add_vdevs(pool=name, dry_run=True, **pools.vdevs(added))
    assert layout(zfs.pool(name=name)) == present
    zfs.add_vdevs(pool=name, **pools.vdevs(added))
    pool = zfs.pool(name=name)
    assert layout(pool) == f"{present} {added}"
    assert (pool.health, pool.status) == (Health.ONLINE, PoolStatus.OK)


@pytest.mark.parametrize(("present", "added"), UNLIKE)
def test_add_unlike(zfs: Zfs, pools: Pools, present: str, added: str) -> None:
    name, vdevs = pools.create(present), pools.vdevs(added)
    with refused(code=Code.POOL_VDEV):
        zfs.add_vdevs(pool=name, **vdevs)
    zfs.add_vdevs(pool=name, force=True, dry_run=True, **vdevs)
    assert layout(zfs.pool(name=name)) == present
    zfs.add_vdevs(pool=name, force=True, **vdevs)
    assert layout(zfs.pool(name=name)) == f"{present} {added}"


@pytest.mark.parametrize("force", [False, True])
def test_add_impossible(zfs: Zfs, pools: Pools, force: bool) -> None:
    pool = pools.create("mirror:2")
    for added in ("log raidz1:3", "special draid1:4", "dedup draid1:4"):
        with refused(code=Code.POOL_VDEV):
            zfs.add_vdevs(pool=pool, force=force, **pools.vdevs(added))
    with refused(code=Code.POOL_NOTHING_TO_ADD):
        zfs.add_vdevs(pool=pool, force=force)


def test_attach_and_detach(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("device:1", mount=True)
    write(pools.root / name, MIB)
    [first] = paths(zfs.pool(name=name).vdevs)
    second, third = pools.files(2)
    zfs.attach_vdev(pool=name, device=first, new_device=second)
    zfs.wait_for_activity(pool=name, activity=WaitActivity.RESILVER)
    pool = zfs.pool(name=name)
    assert layout(pool) == "mirror:2"
    assert pool.scan is not None
    assert (pool.scan.func, pool.scan.state) == (ScanFunc.RESILVER, ScanState.FINISHED)

    zfs.attach_vdev(pool=name, device=first, new_device=third, rebuild=True)
    zfs.wait_for_activity(pool=name, activity=WaitActivity.RESILVER)
    assert paths(zfs.pool(name=name).vdevs) == [first, second.path, third.path]

    zfs.detach_vdev(pool=name, device=first)
    zfs.detach_vdev(pool=name, device=third.path)
    pool = zfs.pool(name=name)
    assert (layout(pool), paths(pool.vdevs)) == ("device:1", [second.path])
    with refused(errnum=errno.ENOTSUP):
        zfs.detach_vdev(pool=name, device=second.path)


def test_mirror_that_gets_too_wide(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("mirror:4")
    first, [new] = paths(zfs.pool(name=name).vdevs)[0], pools.files(1)
    with refused(code=Code.DEVICE_TOO_WIDE):
        zfs.attach_vdev(pool=name, device=first, new_device=new)
    zfs.attach_vdev(pool=name, device=first, new_device=new, force=True)
    assert layout(zfs.pool(name=name)) == "mirror:5"


def test_expand_raidz(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("raidz1:3", mount=True)
    assert zfs.pool(name=name).raidz_expand is None
    data = write(pools.root / name, 4 * MIB)
    zfs.sync_pool(name)
    zfs.attach_vdev(pool=name, device="raidz1-0", new_device=pools.files(1)[0])
    zfs.wait_for_activity(pool=name, activity=WaitActivity.RAIDZ_EXPAND)
    pool = zfs.pool(name=name)
    assert layout(pool) == "raidz1:4"
    assert pool.raidz_expand is not None
    assert (pool.raidz_expand.state, pool.raidz_expand.expanding_vdev) == (ScanState.FINISHED, 0)
    assert 0 < pool.raidz_expand.start_time <= pool.raidz_expand.end_time
    assert pool.raidz_expand.to_reflow > 4 * MIB
    assert pool.raidz_expand.reflowed > 0
    assert not pool.raidz_expand.waiting_for_resilver
    assert (pools.root / name / "data").read_bytes() == data


@pytest.mark.parametrize("rebuild", [False, True])
def test_replace(zfs: Zfs, pools: Pools, rebuild: bool) -> None:
    name = pools.create("mirror:2")
    first, second = paths(zfs.pool(name=name).vdevs)
    [new] = pools.files(1)
    zfs.replace_vdev(pool=name, device=first, new_device=new, rebuild=rebuild)
    zfs.wait_for_activity(pool=name, activity=WaitActivity.REPLACE)
    pool = zfs.pool(name=name)
    assert (layout(pool), paths(pool.vdevs)) == ("mirror:2", [new.path, second])


@pytest.mark.parametrize("named", [False, True])
def test_replace_with_what_is_at_the_same_path(zfs: Zfs, pools: Pools, named: bool) -> None:
    name = pools.create("mirror:2", mount=True)
    data = write(pools.root / name, MIB)
    pool = zfs.pool(name=name)
    first, second = paths(pool.vdevs)
    guid = leaf(pool, first).guid
    zfs.offline_device(pool=name, device=first)
    Path(first).write_bytes(b"")
    with open(first, "r+b") as file:
        file.truncate(128 * MIB)
    new = NewDevice(path=first, is_file=True) if named else None
    zfs.replace_vdev(pool=name, device=first, new_device=new)
    zfs.wait_for_activity(pool=name, activity=WaitActivity.REPLACE)
    pool = zfs.pool(name=name)
    assert (pool.health, paths(pool.vdevs)) == (Health.ONLINE, [first, second])
    assert leaf(pool, first).guid != guid
    assert (pools.root / name / "data").read_bytes() == data


def test_remove(zfs: Zfs, pools: Pools) -> None:
    others = pools.vdevs("log device:1 cache device:1 spares device:1")
    name = pools.create("", storage=pools.files(2, 512 * MIB), mount=True, **others)
    data = write(pools.root / name, 4 * MIB)
    zfs.sync_pool(name)
    pool = zfs.pool(name=name)
    assert pool.removal is None
    _, second, log = paths(pool.vdevs)
    for device in (log, *paths(pool.l2cache), *paths(pool.spares)):
        zfs.remove_vdev(pool=name, device=device)
    pool = zfs.pool(name=name)
    assert (pool.l2cache, pool.spares) == ((), ())

    zfs.remove_vdev(pool=name, device=second)
    zfs.wait_for_activity(pool=name, activity=WaitActivity.REMOVE)
    pool = zfs.pool(name=name)
    assert second not in paths(pool.vdevs)
    assert pool.removal is not None
    assert (pool.removal.state, pool.removal.removing_vdev) == (ScanState.FINISHED, 1)
    assert 0 < pool.removal.to_copy == pool.removal.copied
    assert (pools.root / name / "data").read_bytes() == data
    with refused():
        zfs.cancel_vdev_removal(name)


def test_device_that_the_pool_does_not_have(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("mirror:2")
    [new] = pools.files(1)
    with refused(code=Code.DEVICE_NOT_FOUND, errnum=errno.ENODEV, subject=new.path):
        zfs.attach_vdev(pool=name, device=new.path, new_device=new)
    with refused(code=Code.DEVICE_NOT_FOUND):
        zfs.replace_vdev(pool=name, device=new.path)
    with refused(code=Code.DEVICE_NOT_FOUND):
        zfs.detach_vdev(pool=name, device=new.path)
    with refused(code=Code.DEVICE_NOT_FOUND):
        zfs.remove_vdev(pool=name, device=new.path)
    with refused(code=Code.DEVICE_NOT_FOUND):
        zfs.offline_device(pool=name, device=new.path)
    with refused(code=Code.DEVICE_NOT_FOUND):
        zfs.online_device(pool=name, device=new.path)
    with refused(code=Code.DEVICE_NOT_FOUND):
        zfs.clear_pool_errors(pool=name, device=new.path)


def test_offline_and_online(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("mirror:2 mirror:2")
    first, second, *others = paths(zfs.pool(name=name).vdevs)
    zfs.offline_device(pool=name, device=first)
    pool = zfs.pool(name=name)
    assert (pool.health, pool.status) == (Health.DEGRADED, PoolStatus.OFFLINE_DEV)
    assert pool.reason and pool.action
    states = {path: stats.state for path in (first, second, *others) if (stats := leaf(pool, path).stats)}
    assert states == {first: VdevState.OFFLINE} | dict.fromkeys((second, *others), VdevState.HEALTHY)
    with refused(errnum=errno.EBUSY):
        zfs.offline_device(pool=name, device=second)
    assert zfs.online_device(pool=name, device=first) == VdevState.HEALTHY
    zfs.wait_for_activity(pool=name, activity=WaitActivity.RESILVER)
    pool = zfs.pool(name=name)
    assert (pool.health, pool.status, pool.reason) == (Health.ONLINE, PoolStatus.OK, None)


@pytest.mark.parametrize("temporary", [False, True])
def test_offline_until_the_next_import(zfs: Zfs, pools: Pools, temporary: bool) -> None:
    name = pools.create("mirror:2")
    first = paths(zfs.pool(name=name).vdevs)[0]
    zfs.offline_device(pool=name, device=first, temporary=temporary)
    zfs.export_pool(name=name)
    zfs.import_pool(pool=name, paths=[str(pools.directory)])
    stats = leaf(zfs.pool(name=name), first).stats
    assert stats is not None
    assert stats.state == (VdevState.HEALTHY if temporary else VdevState.OFFLINE)


@pytest.mark.parametrize("expand", [False, True])
def test_device_that_grew(zfs: Zfs, pools: Pools, expand: bool) -> None:
    name = pools.create("device:1")
    pool = zfs.pool(name=name, props=["size"])
    [path] = paths(pool.vdevs)
    with open(path, "r+b") as file:
        file.truncate(512 * MIB)
    zfs.online_device(pool=name, device=path, expand=expand)
    before, after = pool.props["size"].number, zfs.pool(name=name, props=["size"]).props["size"].number
    assert before is not None and after is not None
    assert after == before if not expand else after > 2 * before


def test_missing_device(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("mirror:2")
    pool = zfs.pool(name=name)
    first, second = paths(pool.vdevs)
    guid = leaf(pool, first).guid
    zfs.export_pool(name=name)
    Path(first).unlink()
    zfs.import_pool(pool=name, paths=[str(pools.directory)])
    pool = zfs.pool(name=name)
    assert (pool.health, pool.status) == (Health.DEGRADED, PoolStatus.MISSING_DEV_R)
    missing = leaf(pool, first)
    assert (missing.name, missing.guid) == (str(guid), guid)
    assert missing.stats is not None
    assert missing.stats.state == VdevState.CANT_OPEN
    assert leaf(pool, second).name == second


def test_clearing_the_labels_of_a_disk(zfs: Zfs, pools: Pools) -> None:
    [file] = pools.files(1)
    disk = run("losetup", "--find", "--show", file.path).strip()
    try:
        with open(disk, "rb") as device, mmap.mmap(device.fileno(), MIB, prot=mmap.PROT_READ) as page_cache:
            page_cache.read()
            name = pools.create("", storage=[disk])
            with pytest.raises(OSError) as caught:
                clear_vdev_label(disk)
            assert caught.value.errno == errno.EBUSY
            zfs.export_pool(name=name)
            assert [pool.name for pool in zfs.importable_pools(paths=[disk])] == [name]
            assert clear_vdev_label(disk) == 4
        assert list(zfs.importable_pools(paths=[disk])) == []
        assert clear_vdev_label(disk) == 0
    finally:
        run("losetup", "--detach", disk)
