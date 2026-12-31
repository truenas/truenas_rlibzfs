# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""Encryption keys."""

from __future__ import annotations

from ctypes import Structure, c_char_p, c_size_t, c_uint, c_uint64, c_void_p
from enum import IntEnum

__all__ = ["KeyFormat", "rlibzfs_load_encryption_key_args", "rlibzfs_new_encryption",
    "rlibzfs_change_encryption_key_args"]


class KeyFormat(IntEnum):
    """The format of a key."""

    RAW = 1
    """32 bytes of any value."""
    HEX = 2
    """64 hex digits."""
    PASSPHRASE = 3
    """A passphrase, which is 8 to 512 bytes long."""


class rlibzfs_load_encryption_key_args(Structure):
    """The key that `rlibzfs_load_encryption_key()` loads and `rlibzfs_check_encryption_key()` checks. It is in `key`,
    in the file at `location`, or, when neither is given, in the file that the `keylocation` of the resource names.
    """

    resource: bytes
    """The encryption root. It has to be given."""
    key: int | None
    """The key in the `keyformat` of the resource, or NULL. The library copies it only into memory from
    `memfd_secret()`. The program wipes its own copy.
    """
    key_size: int
    """The size of `key` in bytes."""
    location: bytes | None
    """The `file:///` URI of the file, or NULL."""


class rlibzfs_new_encryption(Structure):
    """A new key, which is either in `key` or in the file at `location`."""

    format: int  # KeyFormat
    """The format of the key. It has to be given."""
    key: int | None
    """The key, or NULL. The library copies it only into memory from `memfd_secret()`. The program wipes its own copy.
    """
    key_size: int
    """The size of `key` in bytes."""
    location: bytes | None
    """The `file:///` URI of the file, or NULL. It becomes the `keylocation`, which is `prompt` for a key in `key`."""
    pbkdf2_iterations: int
    """How many PBKDF2 iterations turn a passphrase into the wrapping key, or 0 for 1300000, which is the least that is
    allowed.
    """


class rlibzfs_change_encryption_key_args(Structure):
    """What `rlibzfs_change_encryption_key()` changes."""

    resource: bytes
    """The encrypted resource. It has to be given."""
    encryption: rlibzfs_new_encryption
    """The new key."""


rlibzfs_load_encryption_key_args._fields_ = [("resource", c_char_p), ("key", c_void_p), ("key_size", c_size_t),
    ("location", c_char_p)]
rlibzfs_new_encryption._fields_ = [("format", c_uint), ("key", c_void_p), ("key_size", c_size_t),
    ("location", c_char_p), ("pbkdf2_iterations", c_uint64)]
rlibzfs_change_encryption_key_args._fields_ = [("resource", c_char_p), ("encryption", rlibzfs_new_encryption)]
