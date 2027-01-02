# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""What a pool shows of devices that fail and of data that is lost."""

from helpers import MIB, Pools, inject, leaf, paths, run, write
import pytest

from truenas_rlibzfs import Health, PoolStatus, VdevState, VdevStats, WaitActivity, Zfs


def stats_of(zfs: Zfs, pool: str, disk: str) -> VdevStats:
    stats = leaf(zfs.pool(name=pool), disk).stats
    assert stats is not None
    return stats


@pytest.mark.parametrize(
    ("error", "on", "counter"),
    [("io", "read", "read_errors"), ("io", "write", "write_errors"), ("corrupt", "read", "checksum_errors")],
)
def test_errors_of_a_device(zfs: Zfs, pools: Pools, error: str, on: str, counter: str) -> None:
    name = pools.create("mirror:2", mount=True)
    disk, other = paths(zfs.pool(name=name).vdevs)
    if on == "write":
        zfs.sync_pool(name)
        with inject("-d", disk, "-e", error, "-T", on, "-f", "100", name):
            write(pools.root / name, 4 * MIB)
            zfs.sync_pool(name)
    else:
        data = write(pools.root / name, 4 * MIB)
        zfs.export_pool(name=name, unmount=True)
        zfs.import_pool(pool=name, paths=[str(pools.directory)], props={"altroot": str(pools.root)})
        zfs.mount_resource(resource=name)
        with inject("-d", disk, "-e", error, "-T", on, "-f", "100", name):
            assert (pools.root / name / "data").read_bytes() == data

    assert getattr(stats_of(zfs, name, disk), counter) > 0
    healthy = stats_of(zfs, name, other)
    assert (healthy.read_errors, healthy.write_errors, healthy.checksum_errors) == (0, 0, 0)
    pool = zfs.pool(name=name)
    assert (pool.status, pool.error_count) == (PoolStatus.FAILING_DEV, 0)

    zfs.clear_pool_errors(pool=name, device=other)
    assert getattr(stats_of(zfs, name, disk), counter) > 0
    zfs.clear_pool_errors(pool=name, device=disk)
    cleared = stats_of(zfs, name, disk)
    assert (cleared.read_errors, cleared.write_errors, cleared.checksum_errors) == (0, 0, 0)
    assert zfs.pool(name=name).status == PoolStatus.OK


def test_faulted_device(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("mirror:2", mount=True)
    disk, _ = paths(zfs.pool(name=name).vdevs)
    run("zinject", "-d", disk, "-A", "fault", name)
    pool = zfs.pool(name=name)
    assert (pool.health, pool.status) == (Health.DEGRADED, PoolStatus.FAULTED_DEV_R)
    assert (pool.vdevs[0].stats is not None) and pool.vdevs[0].stats.state == VdevState.DEGRADED
    faulted = stats_of(zfs, name, disk)
    assert (faulted.state, faulted.health) == (VdevState.FAULTED, Health.FAULTED)

    data = write(pools.root / name, MIB)
    zfs.sync_pool(name)
    assert (pools.root / name / "data").read_bytes() == data

    zfs.clear_pool_errors(pool=name)
    zfs.wait_for_activity(pool=name, activity=WaitActivity.RESILVER)
    pool = zfs.pool(name=name)
    assert (pool.health, pool.status) == (Health.ONLINE, PoolStatus.OK)
    assert stats_of(zfs, name, disk).state == VdevState.HEALTHY


def test_error_log(zfs: Zfs, pools: Pools) -> None:
    assert zfs.error_log(pools.create()) == ()
    name, file = pools.create_with_lost_file()
    pool = zfs.pool(name=name)
    assert (pool.status, pool.error_count) == (PoolStatus.CORRUPT_DATA, 1)
    assert zfs.error_log(name) == (str(file),)
    zfs.unmount_resource(resource=name)
    assert zfs.error_log(name) == (f"{name}:/data",)
