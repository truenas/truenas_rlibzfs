# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Encryption keys."""

from __future__ import annotations

import ctypes
from dataclasses import dataclass, field
from typing import TYPE_CHECKING

from . import abi
from ._call import Handle, optional_to_c, to_c, unsigned
from .abi import KeyFormat

if TYPE_CHECKING:
    from ctypes import _Pointer


@dataclass(frozen=True, slots=True, kw_only=True)
class NewEncryption:
    """A new key, which is either in `key` or in the file at `location`."""

    format: KeyFormat
    """The format of the key."""
    key: bytes | bytearray | None = field(default=None, repr=False)
    """The key. The library copies it only into memory from `memfd_secret()`, and a program can wipe its `bytearray`."""
    location: str | None = None
    """The `file:///` URI of the file. It becomes the `keylocation`, which is `prompt` for a key in `key`."""
    pbkdf2_iterations: int = 0
    """How many PBKDF2 iterations turn a passphrase into the wrapping key, or 0 for 1300000, which is the least that is
    allowed.
    """


def _give_key(
    args: abi.rlibzfs_load_encryption_key_args | abi.rlibzfs_new_encryption, key: bytes | bytearray | None
) -> None:
    if key is not None:
        buffer = ctypes.c_char_p(key) if isinstance(key, bytes) else (ctypes.c_char * len(key)).from_buffer(key)
        # As a pointer rather than a number it keeps the buffer for as long as the arguments.
        setattr(args, "key", ctypes.cast(buffer, ctypes.c_void_p))
        args.key_size = len(key)


def _fill(args: abi.rlibzfs_new_encryption, encryption: NewEncryption) -> None:
    args.format = encryption.format
    _give_key(args, encryption.key)
    args.location = optional_to_c(encryption.location)
    args.pbkdf2_iterations = unsigned(encryption.pbkdf2_iterations)


def given_encryption(encryption: NewEncryption | None) -> _Pointer[abi.rlibzfs_new_encryption]:
    """A new key for C, or NULL."""
    if encryption is None:
        return ctypes.POINTER(abi.rlibzfs_new_encryption)()
    args = abi.rlibzfs_new_encryption()
    _fill(args, encryption)
    return ctypes.pointer(args)


def _load_args(
    resource: str, key: bytes | bytearray | None, location: str | None
) -> abi.rlibzfs_load_encryption_key_args:
    args = abi.rlibzfs_load_encryption_key_args()
    args.resource = to_c(resource)
    _give_key(args, key)
    args.location = optional_to_c(location)
    return args


class KeyCalls(Handle):
    """The calls on encryption keys."""

    def load_encryption_key(
        self, *, resource: str, key: bytes | bytearray | None = None, location: str | None = None
    ) -> None:
        """Loads the key of an encryption root, as `zfs load-key` does. It is `key`, or in the file at `location`, or
        where the `keylocation` of the resource says. A wrong key fails with `EACCES`.
        """
        self._done(self._lib.rlibzfs_load_encryption_key(self._zfs, _load_args(resource, key, location)))

    def check_encryption_key(
        self, *, resource: str, key: bytes | bytearray | None = None, location: str | None = None
    ) -> bool:
        """Whether a key is that of an encryption root, without loading it."""
        is_key = ctypes.c_bool()
        self._done(self._lib.rlibzfs_check_encryption_key(self._zfs, _load_args(resource, key, location), is_key))
        return is_key.value

    def unload_encryption_key(self, resource: str) -> None:
        """Unloads the key of an encryption root, as `zfs unload-key` does. It fails with `EBUSY` while a resource that
        needs the key is mounted or open.
        """
        self._done(self._lib.rlibzfs_unload_encryption_key(self._zfs, to_c(resource)))

    def change_encryption_key(self, *, resource: str, encryption: NewEncryption) -> None:
        """Changes the key of an encrypted resource, as `zfs change-key` does. The key that it has now has to be loaded.
        A resource that used the key of its parent becomes an encryption root.
        """
        args = abi.rlibzfs_change_encryption_key_args()
        args.resource = to_c(resource)
        _fill(args.encryption, encryption)
        self._done(self._lib.rlibzfs_change_encryption_key(self._zfs, args))

    def inherit_encryption_key(self, resource: str) -> None:
        """Makes an encryption root use its parent's key, as `zfs change-key -i` does. Both keys have to be loaded."""
        self._done(self._lib.rlibzfs_inherit_encryption_key(self._zfs, to_c(resource)))
