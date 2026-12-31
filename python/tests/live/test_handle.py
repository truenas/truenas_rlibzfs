# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The opened module and what it lists."""

import errno
import gc
import os

from helpers import refused

from truenas_rlibzfs import UserQuotaType, Zfs


def test_listing_of_what_is_not_there(zfs: Zfs) -> None:
    for read in (
        lambda: next(zfs.child_resources(parent="nosuch")),
        lambda: next(zfs.snapshots(resource="nosuch")),
        lambda: next(zfs.user_space(resource="nosuch", quota_type=UserQuotaType.USER_USED)),
        lambda: next(zfs.pool_history(pool="nosuch")),
    ):
        with refused(errnum=errno.ENOENT):
            read()


def test_handle_that_stays_open(pool: str) -> None:
    gc.collect()
    before = len(os.listdir("/proc/self/fd"))
    zfs = Zfs()
    listing = zfs.walk_resources(root=pool)
    assert len(os.listdir("/proc/self/fd")) > before
    del zfs
    gc.collect()
    assert next(listing).name == pool
    del listing
    gc.collect()
    assert len(os.listdir("/proc/self/fd")) == before
