# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""What the wrapper does on its own, without the ZFS module."""

import ctypes
import errno
import gc
import pickle
from typing import Any, cast

import pytest

from truenas_rlibzfs import (
    Area,
    Code,
    KeyFormat,
    Listing,
    NewEncryption,
    PropertySet,
    Zfs,
    ZfsError,
    abi,
    property_set_names,
)
from truenas_rlibzfs._call import given_props, to_c
from truenas_rlibzfs._key import given_encryption
from truenas_rlibzfs._pool import _pool
from truenas_rlibzfs._vdev import vdev


def test_error_that_loses_its_details_in_a_pickle() -> None:
    with pytest.raises(ZfsError) as caught:
        property_set_names(cast(PropertySet, 0))
    error = caught.value
    assert (error.errno, error.area, error.code) == (errno.EINVAL, Area.CALL, Code.CALL_ARGUMENT)
    assert error.subject == "set"
    copy = pickle.loads(pickle.dumps(error))
    assert (type(copy), str(copy), vars(copy)) == (ZfsError, str(error), vars(error))


def test_text_that_c_would_cut_short() -> None:
    with pytest.raises(ValueError):
        Zfs(history_prefix="tank/a\0b")


@pytest.mark.parametrize("number", [-1, 2**64])
def test_number_that_c_would_cut(number: int) -> None:
    with pytest.raises(OverflowError):
        given_props({"quota": number})
    with pytest.raises(OverflowError):
        given_encryption(NewEncryption(format=KeyFormat.PASSPHRASE, key=b"key", pbkdf2_iterations=number))


def test_path_that_is_not_utf_8() -> None:
    found = vdev(abi.rlibzfs_vdev(name=b"sda", vdev_type=b"disk", type_name=b"disk", path=b"/dev/\xff"))
    assert found.path is not None and to_c(found.path) == b"/dev/\xff"


def test_pool_whose_vdevs_the_kernel_cannot_read() -> None:
    config, status = ctypes.pointer(abi.rlibzfs_pool_config()), ctypes.pointer(abi.rlibzfs_pool_status_info())
    pool = _pool(abi.rlibzfs_pool(name=b"tank", config=config, status=status))
    assert (pool.stats, pool.io_stats, pool.vdevs, pool.scan) == (None, None, (), None)


def test_key_that_a_log_would_show() -> None:
    assert "secret" not in repr(NewEncryption(format=KeyFormat.PASSPHRASE, key=b"secret"))


class Fake:
    """A listing of the C library whose reads give numbers, or fail for None."""

    def __init__(self, *items: int | None) -> None:
        self.items = list(items)
        self.closed = 0

    def read(self, _: object) -> Any:
        assert not self.closed
        ctypes.set_errno(0)
        if not self.items:
            return None
        item = self.items.pop(0)
        if item is None:
            ctypes.set_errno(errno.EIO)
            return None
        return ctypes.pointer(abi.rlibzfs_objset_stats(guid=item))

    def close(self, _: object) -> None:
        self.closed += 1

    def listing(self) -> Listing[int]:
        return Listing("a listing", self.read, self.close, lambda stats: cast(abi.rlibzfs_objset_stats, stats).guid)


def test_listing_with_an_item_that_failed() -> None:
    fake = Fake(1, None, 2)
    listing = fake.listing()
    assert next(listing) == 1
    with pytest.raises(ZfsError):
        next(listing)
    assert list(listing) == [2]
    assert list(listing) == []
    del listing
    gc.collect()
    assert fake.closed == 1


def test_listing_that_is_dropped() -> None:
    fake = Fake(1, 2)
    listing = fake.listing()
    next(listing)
    del listing
    gc.collect()
    assert fake.closed == 1
