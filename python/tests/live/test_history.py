# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The history of pools, and the line that each change logs."""

from collections.abc import Callable
import errno
import os
import socket

from helpers import MIB, Pools, refused
import pytest

from truenas_rlibzfs import (
    InheritSource,
    KeyFormat,
    NewEncryption,
    PoolScan,
    SendStream,
    SnapshotTree,
    Type,
    UserQuota,
    UserQuotaType,
    Zfs,
)


def commands(zfs: Zfs, pool: str) -> list[str]:
    return [record.command for record in zfs.pool_history(pool=pool) if record.command is not None]


def test_records(zfs: Zfs, pools: Pools) -> None:
    name, other = pools.create(), pools.create()
    zfs.create_resource(name=f"{name}/fs")
    records = list(zfs.pool_history(pool=name))
    assert [record.command for record in records] == [
        f"truenas-rlibzfs: zpool create {name}",
        f"truenas-rlibzfs: zfs create {name}/fs",
    ]
    for record in records:
        assert (record.who, record.host) == (os.getuid(), socket.gethostname())
        assert record.time is not None and record.time > 0
        assert (record.internal_name, record.ioctl, record.txg) == (None, None, None)
    assert commands(zfs, other) == [f"truenas-rlibzfs: zpool create {other}"]

    everything = list(zfs.pool_history(pool=name, include_internal=True))
    assert [record for record in everything if record.command is not None] == records
    created = [record for record in everything if record.internal_name == "create"]
    assert f"{name}/fs" in [record.resource for record in created]
    assert all(record.txg for record in created)
    with refused(errnum=errno.ENOENT):
        next(zfs.pool_history(pool="nosuch"))


def test_prefix_and_no_history(zfs: Zfs, pools: Pools) -> None:
    name = pools.create()
    Zfs(history_prefix="by a test: ").create_resource(name=f"{name}/a")
    Zfs(no_history=True).create_resource(name=f"{name}/b")
    with refused(errnum=errno.ENOENT):
        zfs.set_resource_properties(resource=f"{name}/nosuch", props={"atime": "off"})
    assert commands(zfs, name)[1:] == [f"by a test: zfs create {name}/a"]


CHANGES: list[tuple[Callable[[Zfs, str], object], str]] = [
    (lambda zfs, pool: zfs.set_pool_properties(pool=pool, props={"comment": "x"}), "zpool set (properties) POOL"),
    (
        lambda zfs, pool: zfs.set_pool_properties(pool=pool, props={"user:x": "y"}),
        "zpool set (user properties) POOL",
    ),
    (lambda zfs, pool: zfs.upgrade_pool(pool=pool), "zpool upgrade POOL"),
    (lambda zfs, pool: zfs.scan_pool(pool=pool, scan=PoolScan.SCRUB), "zpool scrub POOL"),
    (lambda zfs, pool: zfs.clear_pool_errors(pool=pool), "zpool clear POOL"),
    (lambda zfs, pool: zfs.prefetch_pool(pool), "zpool prefetch POOL"),
    (lambda zfs, pool: zfs.prune_dedup_table(pool=pool, percentage=10), "zpool ddtprune -p 10 POOL"),
    (lambda zfs, pool: zfs.prune_dedup_table(pool=pool, older_than_days=2), "zpool ddtprune -d 2 POOL"),
    (
        lambda zfs, pool: zfs.create_resource(name=f"{pool}/a/b", props={"atime": "off"}, parents=True),
        'zfs create -p POOL/a/b with properties: {"atime":"off"}',
    ),
    (
        lambda zfs, pool: zfs.create_resource(name=f"{pool}/v", kind=Type.VOLUME, size=MIB),
        'zfs create POOL/v with properties: {"volsize":"1048576"}',
    ),
    (
        lambda zfs, pool: zfs.set_resource_properties(resource=f"{pool}/fs", props={"atime": "off", "user:x": "y"}),
        'zfs update POOL/fs with properties: {"atime":"off","user:x":"y"}',
    ),
    (
        lambda zfs, pool: zfs.inherit_resource_property(resource=f"{pool}/fs", property="atime"),
        "zfs inherit atime POOL/fs",
    ),
    (
        lambda zfs, pool: zfs.inherit_resource_property(
            resource=f"{pool}/fs", property="atime", source=InheritSource.RECEIVED
        ),
        "zfs inherit -S atime POOL/fs",
    ),
    (
        lambda zfs, pool: zfs.set_user_quotas(
            resource=f"{pool}/fs", quotas=[UserQuota(quota_type=UserQuotaType.USER_QUOTA, xid=1, value=MIB)]
        ),
        "set 1 ZFS userquotas on POOL/fs",
    ),
    (lambda zfs, pool: zfs.rename_resource(resource=f"{pool}/fs", to=f"{pool}/new"), "zfs rename POOL/fs -> POOL/new"),
    (lambda zfs, pool: zfs.create_snapshots(snapshots=f"{pool}/fs@b"), "zfs snapshot POOL/fs@b"),
    (
        lambda zfs, pool: zfs.create_snapshots(snapshots=SnapshotTree(resource=pool, name="b")),
        "zfs snapshot -r POOL@b",
    ),
    (
        lambda zfs, pool: zfs.rename_snapshot(snapshot=f"{pool}/fs@a", to=f"{pool}/fs@b"),
        "zfs rename POOL/fs@a -> POOL/fs@b",
    ),
    (lambda zfs, pool: zfs.hold_snapshots(snapshots=f"{pool}/fs@a", tag="t"), "zfs hold t POOL/fs@a"),
    (lambda zfs, pool: zfs.rollback_resource(snapshot=f"{pool}/fs@a"), "zfs rollback POOL/fs -> POOL/fs@a"),
    (
        lambda zfs, pool: zfs.clone_snapshot(snapshot=f"{pool}/fs@a", target=f"{pool}/clone"),
        "zfs clone POOL/fs@a -> POOL/clone",
    ),
    (lambda zfs, pool: zfs.destroy_snapshots(snapshots=f"{pool}/fs@a"), "zfs destroy POOL/fs@a"),
    (lambda zfs, pool: zfs.destroy_resource(resource=f"{pool}/fs", recursive=True), "zfs destroy -r POOL/fs"),
    (
        lambda zfs, pool: zfs.create_resource(
            name=f"{pool}/enc", encryption=NewEncryption(format=KeyFormat.HEX, key=b"ab" * 32)
        ),
        'zfs create POOL/enc with properties: {"keyformat":"hex","encryption":"on"}',
    ),
    (
        lambda zfs, pool: zfs.local_replicate(
            stream=SendStream(snapshot=f"{pool}/fs@a"), target=f"{pool}/copy", no_mount=True
        ),
        "zfs send POOL/fs@a | zfs receive POOL/copy",
    ),
    (
        lambda zfs, pool: zfs.local_replicate(
            stream=SendStream(
                snapshot=f"{pool}/fs@a",
                replicate=True,
                properties=True,
                large_blocks=True,
                embed_data=True,
                compressed=True,
                raw=True,
            ),
            target=f"{pool}/copy",
            force=True,
            resumable=True,
            no_mount=True,
            props={"atime": "off"},
        ),
        "zfs send -R -p -L -e -c -w POOL/fs@a | zfs receive -F -s POOL/copy (with -o property overrides)",
    ),
]


@pytest.mark.parametrize(("change", "line"), CHANGES, ids=[line for _, line in CHANGES])
def test_change_logs_a_line(zfs: Zfs, pools: Pools, change: Callable[[Zfs, str], object], line: str) -> None:
    name = pools.create(disabled_features=["edonr"])
    zfs.create_resource(name=f"{name}/fs")
    zfs.create_snapshots(snapshots=f"{name}/fs@a")
    before = commands(zfs, name)
    change(zfs, name)
    assert commands(zfs, name)[len(before) :] == [f"truenas-rlibzfs: {line.replace('POOL', name)}"]


@pytest.mark.parametrize(("intermediates", "flag"), [(False, "-i"), (True, "-I")])
def test_line_of_an_incremental_replication(zfs: Zfs, pools: Pools, intermediates: bool, flag: str) -> None:
    name = pools.create()
    source, target = f"{name}/fs", f"{name}/copy"
    zfs.create_resource(name=source)
    for snapshot in ("a", "b"):
        zfs.create_snapshots(snapshots=f"{source}@{snapshot}")
    zfs.local_replicate(stream=SendStream(snapshot=f"{source}@a"), target=target, no_mount=True)
    delta = SendStream(snapshot=f"{source}@b", from_name=f"{source}@a", intermediates=intermediates)
    zfs.local_replicate(stream=delta, target=target, no_mount=True)
    line = f"zfs send {flag} {source}@a {source}@b | zfs receive {target}"
    assert commands(zfs, name)[-1] == f"truenas-rlibzfs: {line}"
