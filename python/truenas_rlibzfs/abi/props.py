# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""The values of properties."""

from __future__ import annotations

from ctypes import POINTER, Structure, c_char_p, c_size_t, c_uint, c_uint64
from enum import IntEnum
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["ValueType", "Source", "rlibzfs_prop", "rlibzfs_props", "rlibzfs_new_prop"]


class ValueType(IntEnum):
    """How a value is typed."""

    NUMBER = 1
    """A number, in `number`."""
    INDEX = 2
    """One of the values of an index property. `number` has its number and `text` its name, which is NULL when the
    property has no name for the number.
    """
    STRING = 3
    """Text, in `text`."""
    NAMES = 4
    """Names, in `names`: a snapshot's clones."""
    GUIDS = 5
    """GUIDs, in `guids`: those of the snapshots that a resource was redacted with."""


class Source(IntEnum):
    """Where the value of a property comes from."""

    NONE = 0
    """The value is a statistic or is fixed, so it has no source."""
    DEFAULT = 1
    """Nothing set the property."""
    TEMPORARY = 2
    """It is set for as long as the pool is imported or the filesystem is mounted."""
    LOCAL = 3
    """It is set on the object itself."""
    INHERITED = 4
    """It is inherited from the resource in `source_name`."""
    RECEIVED = 5
    """It was received in a send stream."""


class rlibzfs_prop(Structure):
    """A property that an object has."""

    name: bytes
    """The name."""
    value_type: int  # ValueType
    """How the value is typed, which says where it is."""
    number: int
    """The value of a number or index property, or `RLIBZFS_NONE`."""
    text: bytes | None
    """The value of a string property, the name of an index property's value, or NULL."""
    names: _Pointer[c_char_p]
    """The names of a value that is a list of them."""
    num_names: int
    """How many there are."""
    guids: _Pointer[c_uint64]
    """The GUIDs of a value that is a list of them."""
    num_guids: int
    """How many there are."""
    source: int  # Source
    """Where the value comes from."""
    source_name: bytes | None
    """The resource that the property is inherited from, or NULL. It is empty for a pool's or vdev's."""


class rlibzfs_props(Structure):
    """The properties of an object: those that ZFS defines, in its order, and then the user properties, whose names hold
    a colon.
    """

    items: _Pointer[rlibzfs_prop]
    """The properties."""
    count: int
    """How many there are."""


class rlibzfs_new_prop(Structure):
    """A property to set, with its value either in `text` or in `number`."""

    name: bytes
    """The name of the property. That of a user property holds a colon. It has to be given."""
    text: bytes | None
    """The value as text: that of a string or user property, the name of an index property's value, such as `lz4` or
    `off`, or `none` for a number property that takes it. NULL when the value is in `number`.
    """
    number: int
    """The value of a number property, which for a size is in bytes, or the number of an index property's value."""


rlibzfs_prop._fields_ = [("name", c_char_p), ("value_type", c_uint), ("number", c_uint64), ("text", c_char_p),
    ("names", POINTER(c_char_p)), ("num_names", c_size_t), ("guids", POINTER(c_uint64)), ("num_guids", c_size_t),
    ("source", c_uint), ("source_name", c_char_p)]
rlibzfs_props._fields_ = [("items", POINTER(rlibzfs_prop)), ("count", c_size_t)]
rlibzfs_new_prop._fields_ = [("name", c_char_p), ("text", c_char_p), ("number", c_uint64)]
