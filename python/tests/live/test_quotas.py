# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""What users, groups and projects use and may use."""

from collections.abc import Iterator
import os
from pathlib import Path

from helpers import MIB, refused, write
import pytest

from truenas_rlibzfs import Code, UserQuota, UserQuotaType, UserSpace, Zfs

LIMITS = [quota_type for quota_type in UserQuotaType if quota_type.name.endswith("QUOTA")]


def figures(zfs: Zfs, resource: str, quota_type: UserQuotaType) -> dict[int, int]:
    return {space.xid: space.value for space in zfs.user_space(resource=resource, quota_type=quota_type)}


@pytest.mark.parametrize("limit", LIMITS, ids=lambda limit: limit.name)
def test_limits(zfs: Zfs, fs: str, limit: UserQuotaType) -> None:
    assert figures(zfs, fs, limit) == {}
    assert zfs.user_quota(resource=fs, quota_type=limit, xid=1000) == 0
    limits = {1000: MIB, 1001: 2 * MIB, 2**32 - 2: 3 * MIB}
    zfs.set_user_quotas(
        resource=fs, quotas=(UserQuota(quota_type=limit, xid=xid, value=value) for xid, value in limits.items())
    )
    assert figures(zfs, fs, limit) == limits
    assert zfs.user_quota(resource=fs, quota_type=limit, xid=1001) == 2 * MIB
    assert all(figures(zfs, fs, other) == {} for other in LIMITS if other != limit)
    zfs.set_user_quotas(resource=fs, quotas=[UserQuota(quota_type=limit, xid=1000, value=0)])
    assert figures(zfs, fs, limit).keys() == limits.keys() - {1000}


def test_usage(zfs: Zfs, fs: str, mounted: Path) -> None:
    for name, uid, gid in (("a", 1000, 2000), ("b", 1001, 2000), ("c", 1001, 2001)):
        write(mounted, 200_000, name)
        os.chown(mounted / name, uid, gid)
    zfs.sync_pool(fs.partition("/")[0])
    users = figures(zfs, fs, UserQuotaType.USER_USED)
    assert users[1000] >= 200_000 and users[1001] >= 400_000
    user = UserSpace(xid=1000, value=users[1000])
    assert user in zfs.user_space(resource=fs, quota_type=UserQuotaType.USER_USED)
    groups = figures(zfs, fs, UserQuotaType.GROUP_USED)
    assert groups[2000] >= 400_000 and groups[2001] >= 200_000
    assert zfs.user_quota(resource=fs, quota_type=UserQuotaType.USER_USED, xid=1000) == users[1000]
    objects = figures(zfs, fs, UserQuotaType.USER_OBJ_USED)
    assert (objects[1000], objects[1001]) == (1, 2)
    objects = figures(zfs, fs, UserQuotaType.GROUP_OBJ_USED)
    assert (objects[2000], objects[2001]) == (2, 1)


def test_more_figures_than_one_read_returns(zfs: Zfs, fs: str) -> None:
    limits = {xid: xid * MIB for xid in range(1, 3000)}
    quotas = [UserQuota(quota_type=UserQuotaType.USER_QUOTA, xid=xid, value=value) for xid, value in limits.items()]
    zfs.set_user_quotas(resource=fs, quotas=quotas)
    assert figures(zfs, fs, UserQuotaType.USER_QUOTA) == limits


def test_limits_that_are_refused(zfs: Zfs, fs: str) -> None:
    good = UserQuota(quota_type=UserQuotaType.USER_QUOTA, xid=1000, value=MIB)
    with refused(code=Code.PROPERTY_READONLY):
        zfs.set_user_quotas(
            resource=fs, quotas=[good, UserQuota(quota_type=UserQuotaType.USER_USED, xid=1000, value=MIB)]
        )

    def quotas() -> Iterator[UserQuota]:
        yield good
        raise RuntimeError("no more")

    with pytest.raises(RuntimeError, match="no more"):
        zfs.set_user_quotas(resource=fs, quotas=quotas())
    assert figures(zfs, fs, UserQuotaType.USER_QUOTA) == {}
