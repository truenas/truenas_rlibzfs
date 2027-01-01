# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The fixtures of the live tests, which run as root. A test changes only the pools and resources that it creates."""

from collections.abc import Iterator
import os
from pathlib import Path

from helpers import MIB, Pools, settle, unique
import pytest

from truenas_rlibzfs import Zfs


@pytest.fixture(scope="session", autouse=True)
def module() -> None:
    if "TRUENAS_RLIBZFS_TEST_POOL" not in os.environ:
        reason = "TRUENAS_RLIBZFS_TEST_POOL does not name the pools that tools/fixture.sh built"
        assert "TRUENAS_RLIBZFS_REQUIRE_ZFS" not in os.environ, reason
        pytest.skip(reason)


@pytest.fixture
def zfs() -> Zfs:
    return Zfs()


@pytest.fixture
def pools(tmp_path: Path) -> Iterator[Pools]:
    """Makes pools for one test."""
    pools = Pools(tmp_path)
    yield pools
    pools.destroy()


@pytest.fixture(scope="module")
def pool(tmp_path_factory: pytest.TempPathFactory) -> Iterator[str]:
    """A pool that the tests of a file share, for those that need only resources of their own."""
    pools = Pools(tmp_path_factory.mktemp("shared"))
    yield pools.create("", storage=pools.files(1, 1024 * MIB), mount=True)
    pools.destroy()


@pytest.fixture
def fs(zfs: Zfs, pool: str) -> Iterator[str]:
    """A mounted filesystem for one test, which goes with all beneath it."""
    name = f"{pool}/{unique('fs')}"
    zfs.create_resource(name=name, mount=True)
    yield name
    if zfs.resource_exists(name):
        settle()
        zfs.destroy_resource(resource=name, recursive=True, clones=True, release_holds=True, unmount=True)


@pytest.fixture
def mounted(zfs: Zfs, fs: str) -> Path:
    """Where the test's filesystem is mounted."""
    mount_point = zfs.resource(name=fs, mount_point=True).mount_point
    assert mount_point is not None
    return Path(mount_point)
