# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Creating pools."""

import errno
import re
from typing import Any

from helpers import MIB, Pools, layout, paths, refused, unique
import pytest

from truenas_rlibzfs import (
    Code,
    FeatureState,
    Health,
    KeyFormat,
    NewDevice,
    NewEncryption,
    NewVdev,
    PoolStatus,
    Source,
    VdevLayout,
    Zfs,
    ZfsError,
)

LAYOUTS = [
    "device:1",
    "device:1 device:1 device:1",
    "mirror:2",
    "mirror:4",
    "raidz1:3",
    "raidz2:4",
    "raidz3:5",
    "mirror:2 mirror:2",
    "raidz1:3 raidz1:3",
    "mirror:2 log device:1",
    "mirror:2 log mirror:2",
    "device:1 cache device:1 device:1",
    "mirror:2 spares device:1",
    "mirror:2 special mirror:2",
    "raidz1:3 dedup mirror:2",
    "raidz2:4 special mirror:2",
    "device:1 special device:1 dedup device:1",
    "raidz1:3 log mirror:2 special raidz1:3 dedup mirror:3 cache device:1 spares device:1 device:1",
]

# What `force` does not allow.
IMPOSSIBLE = [
    "draid1:1",
    "mirror:2 log raidz1:3",
    "raidz1:3 special draid1:4",
    "raidz1:3 dedup draid1:4",
]

# What `force` allows.
UNWISE = [
    "mirror:1",
    "raidz1:1",
    "raidz2:2",
    "raidz3:3",
    "mirror:2 raidz1:3",
    "raidz1:3 draid1:4",
    "mirror:2 device:1",
    "raidz1:3 raidz1:4",
    "mirror:2 mirror:3",
    "raidz1:3 raidz2:4",
    "mirror:5",
    "raidz2:16",
    "mirror:2 special device:1",
    "raidz1:3 dedup device:1",
]


@pytest.mark.parametrize("wanted", LAYOUTS)
def test_layout(zfs: Zfs, pools: Pools, wanted: str) -> None:
    pool = zfs.pool(name=pools.create(wanted))
    assert layout(pool) == wanted
    assert (pool.health, pool.status, pool.reason, pool.action) == (Health.ONLINE, PoolStatus.OK, None, None)


@pytest.mark.parametrize(
    ("kind", "devices", "options", "type_name", "spares"),
    [
        (VdevLayout.DRAID1, 4, {}, "draid1:3d:4c:0s", []),
        (VdevLayout.DRAID1, 4, {"draid_spares": 1}, "draid1:2d:4c:1s", ["draid1-0-0"]),
        (VdevLayout.DRAID1, 11, {"draid_spares": 1}, "draid1:8d:11c:1s", ["draid1-0-0"]),
        (VdevLayout.DRAID2, 7, {"draid_data": 2, "draid_spares": 2}, "draid2:2d:7c:2s", ["draid2-0-0", "draid2-0-1"]),
        (VdevLayout.DRAID3, 6, {"draid_data": 2}, "draid3:2d:6c:0s", []),
    ],
)
def test_draid(
    zfs: Zfs, pools: Pools, kind: VdevLayout, devices: int, options: dict[str, int], type_name: str, spares: list[str]
) -> None:
    pool = zfs.pool(name=pools.create("", storage=[NewVdev(layout=kind, devices=pools.files(devices), **options)]))
    [vdev] = pool.vdevs
    assert (vdev.type_name, len(vdev.children), pool.health) == (type_name, devices, Health.ONLINE)
    assert [(spare.name, spare.top_guid) for spare in pool.spares] == [(spare, vdev.guid) for spare in spares]


@pytest.mark.parametrize(
    ("devices", "options"), [(4, {"draid_data": 4}), (4, {"draid_spares": 3}), (120, {"draid_spares": 101})]
)
def test_draid_that_its_devices_do_not_allow(zfs: Zfs, devices: int, options: dict[str, int]) -> None:
    files = [NewDevice(path=f"/nowhere/{number}", is_file=True) for number in range(devices)]
    vdev = NewVdev(layout=VdevLayout.DRAID1, devices=files, **options)
    with refused(code=Code.POOL_VDEV):
        zfs.create_pool(name=unique("pytest"), storage=[vdev], force=True, dry_run=True)


@pytest.mark.parametrize("wanted", IMPOSSIBLE)
@pytest.mark.parametrize("force", [False, True])
def test_impossible_layout(zfs: Zfs, pools: Pools, wanted: str, force: bool) -> None:
    with refused(code=Code.POOL_VDEV):
        zfs.create_pool(name=unique("pytest"), force=force, **pools.vdevs(wanted))


@pytest.mark.parametrize("count", [0, 2])
def test_several_devices_without_a_layout(zfs: Zfs, pools: Pools, count: int) -> None:
    with refused(code=Code.CALL_ARGUMENT):
        zfs.create_pool(name=unique("pytest"), **pools.vdevs(f"device:{count}"))


@pytest.mark.parametrize("wanted", UNWISE)
def test_unwise_layout(zfs: Zfs, pools: Pools, wanted: str) -> None:
    name, vdevs = unique("pytest"), pools.vdevs(wanted)
    with refused(code=Code.POOL_VDEV):
        zfs.create_pool(name=name, **vdevs)
    zfs.create_pool(name=name, force=True, dry_run=True, **vdevs)


@pytest.mark.parametrize(
    ("wanted", "named"),
    [("mirror:2 mirror:2 device:1", "storage vdev 2"), ("device:1 log device:1 raidz1:3", "log vdev 1")],
)
def test_refusal_that_does_not_name_the_vdev(zfs: Zfs, pools: Pools, wanted: str, named: str) -> None:
    with pytest.raises(ZfsError, match=named):
        zfs.create_pool(name=unique("pytest"), dry_run=True, **pools.vdevs(wanted))


def test_pool_that_force_allows(zfs: Zfs, pools: Pools) -> None:
    assert layout(zfs.pool(name=pools.create("mirror:2 raidz1:3", force=True))) == "mirror:2 raidz1:3"


def test_pool_without_storage(zfs: Zfs, pools: Pools) -> None:
    with refused(code=Code.POOL_NO_STORAGE):
        zfs.create_pool(name=unique("pytest"), storage=[], **pools.vdevs("log device:1"))


def test_bare_devices(zfs: Zfs, pools: Pools) -> None:
    files = pools.files(4)
    pool = zfs.pool(name=pools.create("", storage=files[:2], log=[files[2]], cache=[files[3]]))
    assert layout(pool) == "device:1 device:1 log device:1 cache device:1"
    assert paths((*pool.vdevs, *pool.l2cache)) == [file.path for file in files]


@pytest.mark.parametrize(
    ("device", "errnum"),
    [
        ("disk0", errno.EINVAL),
        ("/nowhere/disk0", errno.ENOENT),
        (NewDevice(path="/nowhere/disk0", is_file=True), errno.ENOENT),
    ],
)
def test_device_that_cannot_be_used(zfs: Zfs, device: str | NewDevice, errnum: int) -> None:
    with refused(errnum=errnum):
        zfs.create_pool(name=unique("pytest"), storage=[device])


@pytest.mark.parametrize("name", ["mirror", "raidz1", "draid2", "spare9", "log", "1tank", "tank/a", "x" * 256])
def test_bad_name(zfs: Zfs, pools: Pools, name: str) -> None:
    with refused(code=Code.POOL_BAD_NAME, subject=name):
        zfs.create_pool(name=name, dry_run=True, force=True, **pools.vdevs("device:1"))


@pytest.mark.parametrize(
    ("options", "code", "subject"),
    [
        ({"props": {"ashift": 99}}, Code.PROPERTY_BAD_VALUE, "ashift"),
        ({"props": {"autotrim": "sometimes"}}, Code.PROPERTY_NO_SUCH_VALUE, "autotrim"),
        ({"props": {"health": "ONLINE"}}, Code.PROPERTY_READONLY, "health"),
        ({"props": {"nosuch": "x"}}, Code.PROPERTY_UNKNOWN, "nosuch"),
        ({"root_props": {"compression": "bogus"}}, Code.PROPERTY_NO_SUCH_VALUE, "compression"),
        ({"root_props": {"recordsize": 3 * MIB}}, Code.PROPERTY_BAD_VALUE, "recordsize"),
        ({"root_props": {"volsize": 16 * MIB}}, Code.PROPERTY_GIVEN_BY_ARGS, "volsize"),
        ({"root_props": {"volblocksize": 8192}}, Code.PROPERTY_NOT_FOR_TYPE, "volblocksize"),
        ({"root_props": {"keylocation": "prompt"}}, Code.PROPERTY_GIVEN_BY_ARGS, "keylocation"),
        ({"root_props": {"keyformat": "raw"}}, Code.PROPERTY_GIVEN_BY_ARGS, "keyformat"),
        ({"root_props": {"pbkdf2iters": 1_300_000}}, Code.PROPERTY_GIVEN_BY_ARGS, "pbkdf2iters"),
        ({"root_props": {"encryption": "on"}}, Code.PROPERTY_BAD_VALUE, "encryption"),
        ({"features": ["nosuch"]}, Code.PROPERTY_UNKNOWN, None),
        ({"disabled_features": ["nosuch"]}, Code.PROPERTY_UNKNOWN, None),
    ],
)
def test_bad_property(zfs: Zfs, pools: Pools, options: dict[str, Any], code: Code, subject: str | None) -> None:
    with refused(code=code, subject=subject):
        zfs.create_pool(name=unique("pytest"), dry_run=True, **pools.vdevs("device:1"), **options)


def test_dry_run(zfs: Zfs, pools: Pools) -> None:
    name = unique("pytest")
    zfs.create_pool(name=name, dry_run=True, mount=True, **pools.vdevs("mirror:2"))
    assert not zfs.pool_exists(name)
    assert list(zfs.importable_pools(paths=[str(pools.directory)])) == []


def test_name_that_is_taken(zfs: Zfs, pools: Pools) -> None:
    name = pools.create()
    with refused(errnum=errno.EEXIST):
        zfs.create_pool(name=name, **pools.vdevs("device:1"))
    zfs.create_pool(name=name, storage=["/nowhere/disk0"], dry_run=True)


def test_properties(zfs: Zfs, pools: Pools) -> None:
    name = pools.create(
        props={"ashift": 13, "comment": "from pytest", "user:pool": "x"},
        root_props={"compression": "zstd-3", "recordsize": MIB, "user:root": "y"},
    )
    pool = zfs.pool(name=name, props=["ashift", "comment"], user_props=True)
    assert pool.props["ashift"].number == 13
    [vdev] = pool.vdevs
    assert vdev.stats is not None
    assert (vdev.stats.configured_ashift, vdev.stats.pspace) == (13, 128 * MIB)
    assert (pool.props["comment"].text, pool.props["user:pool"].text) == ("from pytest", "x")
    root = zfs.resource(name=name, props=["compression", "recordsize"], user_props=True)
    assert {prop: value.text or value.number for prop, value in root.props.items()} == {
        "compression": "zstd-3",
        "recordsize": MIB,
        "user:root": "y",
    }
    assert {value.source for value in root.props.values()} == {Source.LOCAL}


def test_features(zfs: Zfs, pools: Pools) -> None:
    every = zfs.pool(name=pools.create()).features
    assert FeatureState.DISABLED not in every.values()
    off = {"edonr", "zstd_compress"}
    some = zfs.pool(name=pools.create(disabled_features=off)).features
    assert {name for name, state in some.items() if state == FeatureState.DISABLED} == off
    old = zfs.pool(name=pools.create(props={"compatibility": "zol-0.8"}, features=["edonr"])).features
    assert old["edonr"] != FeatureState.DISABLED
    assert old["zstd_compress"] == FeatureState.DISABLED


def test_encrypted_root(zfs: Zfs, pools: Pools) -> None:
    key = NewEncryption(format=KeyFormat.PASSPHRASE, key=b"correct horse")
    name = pools.create(encryption=key, root_props={"encryption": "aes-128-gcm"})
    root = zfs.resource(name=name, props=["keyformat"], encryption=True)
    assert root.encryption == (name, True, "prompt", True)
    assert root.props["encryption"].text == "aes-128-gcm"
    assert root.props["keyformat"].text == "passphrase"


def test_mount(zfs: Zfs, pools: Pools) -> None:
    assert zfs.resource(name=pools.create(), mount_point=True).mount_point is None
    name = pools.create(mount=True)
    assert zfs.resource(name=name, mount_point=True).mount_point == str(pools.root / name)


def test_history_line(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("mirror:2", props={"comment": "a"})
    commands = [record.command or "" for record in zfs.pool_history(pool=name)]
    assert len(commands) == 1
    assert re.match(rf"truenas-rlibzfs: zpool create .*{name}", commands[0])
