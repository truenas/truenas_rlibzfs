# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Scrubs and trims."""

from collections.abc import Iterator
import errno
import fcntl
from pathlib import Path

from helpers import MIB, Pools, leaf, paths, refused, write
import pytest

from truenas_rlibzfs import (
    ActionState,
    Code,
    PoolScan,
    PoolTrim,
    ScanFunc,
    ScanState,
    ScanStats,
    WaitActivity,
    Zfs,
    ZfsError,
)


@pytest.fixture
def held_scans() -> Iterator[None]:
    """Keeps scans from going on. Only one test at a time does so, since the others would end it."""
    held = Path("/sys/module/zfs/parameters/zfs_scan_suspend_progress")
    with held.open() as file:
        fcntl.flock(file, fcntl.LOCK_EX)
        held.write_text("1")
        yield
        held.write_text("0")


def scan_of(zfs: Zfs, pool: str) -> ScanStats:
    scan = zfs.pool(name=pool).scan
    assert scan is not None
    return scan


def test_scrub(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("mirror:2", mount=True)
    write(pools.root / name, 4 * MIB)
    zfs.sync_pool(name)
    assert zfs.pool(name=name).scan is None
    assert not zfs.wait_for_activity(pool=name, activity=WaitActivity.SCRUB)
    with refused(code=Code.POOL_NOT_SCRUBBING, errnum=errno.ENOENT):
        zfs.scan_pool(pool=name, scan=PoolScan.STOP)

    zfs.scan_pool(pool=name, scan=PoolScan.SCRUB)
    zfs.wait_for_activity(pool=name, activity=WaitActivity.SCRUB)
    scan = scan_of(zfs, name)
    assert (scan.func, scan.state, scan.errors, scan.percent_done) == (ScanFunc.SCRUB, ScanState.FINISHED, 0, None)
    assert scan.start_time is not None and scan.end_time is not None
    assert 0 < scan.start_time <= scan.end_time
    assert scan.examined >= 4 * MIB


def test_pausing_and_stopping_a_scrub(zfs: Zfs, pools: Pools, held_scans: None) -> None:
    name = pools.create("mirror:2")
    zfs.scan_pool(pool=name, scan=PoolScan.SCRUB)
    running = scan_of(zfs, name)
    assert (running.state, running.pass_scrub_pause) == (ScanState.SCANNING, 0)
    assert running.percent_done is not None and 0 <= running.percent_done < 100
    with refused(code=Code.POOL_SCRUBBING, errnum=errno.EBUSY):
        zfs.scan_pool(pool=name, scan=PoolScan.SCRUB)

    zfs.scan_pool(pool=name, scan=PoolScan.PAUSE)
    with refused(code=Code.POOL_SCRUB_PAUSED, errnum=errno.EBUSY):
        zfs.scan_pool(pool=name, scan=PoolScan.PAUSE)
    paused = scan_of(zfs, name)
    assert paused.state == ScanState.SCANNING
    assert paused.pass_scrub_pause >= (running.start_time or 0) > 0

    zfs.scan_pool(pool=name, scan=PoolScan.SCRUB)
    resumed = scan_of(zfs, name)
    assert (resumed.state, resumed.pass_scrub_pause) == (ScanState.SCANNING, 0)
    assert resumed.start_time == running.start_time

    zfs.scan_pool(pool=name, scan=PoolScan.STOP)
    assert scan_of(zfs, name).state == ScanState.CANCELED


def test_scrub_while_an_error_scrub_is_there(zfs: Zfs, pools: Pools, held_scans: None) -> None:
    name, _ = pools.create_with_lost_file()
    zfs.scan_pool(pool=name, scan=PoolScan.ERROR_SCRUB)
    with refused(code=Code.POOL_ERROR_SCRUBBING, errnum=errno.EBUSY):
        zfs.scan_pool(pool=name, scan=PoolScan.SCRUB)
    zfs.scan_pool(pool=name, scan=PoolScan.PAUSE)
    with refused(code=Code.POOL_ERROR_SCRUB_PAUSED, errnum=errno.EBUSY):
        zfs.scan_pool(pool=name, scan=PoolScan.SCRUB)
    zfs.scan_pool(pool=name, scan=PoolScan.STOP)
    zfs.scan_pool(pool=name, scan=PoolScan.SCRUB)


def test_progress_of_an_error_scrub(zfs: Zfs, pools: Pools, held_scans: None) -> None:
    name, _ = pools.create_with_lost_file()
    zfs.scan_pool(pool=name, scan=PoolScan.ERROR_SCRUB)
    running = scan_of(zfs, name)
    assert (running.func, running.state) == (ScanFunc.NONE, ScanState.NONE)
    assert (running.error_scrub_func, running.error_scrub_state) == (ScanFunc.ERRORSCRUB, ScanState.ERRORSCRUBBING)
    assert (running.error_scrub_examined, running.pass_error_scrub_pause) == (0, 0)
    assert running.error_scrub_to_be_examined > 0

    zfs.scan_pool(pool=name, scan=PoolScan.PAUSE)
    assert scan_of(zfs, name).pass_error_scrub_pause >= running.error_scrub_start > 0
    zfs.scan_pool(pool=name, scan=PoolScan.ERROR_SCRUB)
    assert scan_of(zfs, name).pass_error_scrub_pause == 0

    zfs.scan_pool(pool=name, scan=PoolScan.STOP)
    stopped = scan_of(zfs, name)
    assert stopped.error_scrub_state == ScanState.CANCELED
    assert stopped.error_scrub_end >= running.error_scrub_start


@pytest.mark.parametrize(("rebuild", "code"), [(False, Code.POOL_RESILVERING), (True, Code.POOL_REBUILDING)])
def test_scrub_while_a_new_device_is_filled(
    zfs: Zfs, pools: Pools, held_scans: None, rebuild: bool, code: Code
) -> None:
    name = pools.create()
    [device], [new] = paths(zfs.pool(name=name).vdevs), pools.files(1)
    zfs.attach_vdev(pool=name, device=device, new_device=new, rebuild=rebuild)
    zfs.sync_pool(name)
    with refused(code=code, errnum=errno.EBUSY):
        zfs.scan_pool(pool=name, scan=PoolScan.SCRUB)


@pytest.mark.parametrize(
    ("feature", "scan"), [("resilver_defer", PoolScan.RESILVER), ("head_errlog", PoolScan.ERROR_SCRUB)]
)
def test_scan_whose_feature_is_off(zfs: Zfs, pools: Pools, feature: str, scan: PoolScan) -> None:
    name = pools.create(disabled_features=[feature])
    with pytest.raises(ZfsError) as caught:
        zfs.scan_pool(pool=name, scan=scan)
    error = caught.value
    assert (error.code, error.errno) == (Code.POOL_NEEDS_FEATURE, errno.ENOTSUP)
    assert [failure.name for failure in error.failures] == [feature]


@pytest.fixture
def holed(zfs: Zfs, pools: Pools) -> tuple[str, list[str]]:
    """A pool with free space in many places, whose trim takes long, and the paths of its devices."""
    name = pools.create("device:1 device:1", mount=True)
    directory: Path = pools.root / name
    for number in range(32):
        write(directory, MIB, str(number))
    zfs.sync_pool(name)
    for number in range(0, 32, 2):
        (directory / str(number)).unlink()
    zfs.sync_pool(name)
    return name, paths(zfs.pool(name=name).vdevs)


def test_trim(zfs: Zfs, holed: tuple[str, list[str]]) -> None:
    name, disks = holed

    def states() -> list[int]:
        return [stats.trim_state for disk in disks if (stats := leaf(zfs.pool(name=name), disk).stats)]

    assert states() == [ActionState.NONE] * 2
    zfs.trim_pool(pool=name, trim=PoolTrim.START, rate=1)
    assert states() == [ActionState.ACTIVE] * 2
    zfs.trim_pool(pool=name, trim=PoolTrim.SUSPEND, devices=disks[:1])
    assert states() == [ActionState.SUSPENDED, ActionState.ACTIVE]
    suspended = leaf(zfs.pool(name=name), disks[0]).guid
    assert not zfs.wait_for_activity(pool=name, activity=WaitActivity.TRIM, vdev_guid=suspended)
    zfs.trim_pool(pool=name, trim=PoolTrim.CANCEL)
    assert states() == [ActionState.CANCELED] * 2
    with refused(code=Code.POOL_NOT_TRIMMING):
        zfs.trim_pool(pool=name, trim=PoolTrim.SUSPEND)
    with refused(code=Code.DEVICE_NOT_FOUND):
        zfs.trim_pool(pool=name, trim=PoolTrim.START, devices=["nosuch"])
    with refused(code=Code.KERNEL_ITEMS_FAILED):
        zfs.trim_pool(pool=name, trim=PoolTrim.START, secure=True)

    zfs.trim_pool(pool=name, trim=PoolTrim.START, devices=disks[1:])
    zfs.wait_for_activity(pool=name, activity=WaitActivity.TRIM)
    assert states() == [ActionState.CANCELED, ActionState.COMPLETE]
