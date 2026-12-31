# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""The handle, freeing results, and the tables of properties and features."""

from __future__ import annotations

from ctypes import POINTER, Structure, c_bool, c_char_p, c_size_t, c_uint, c_uint32, c_uint64, c_void_p
from enum import IntEnum
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["RLIBZFS_ABI_VERSION", "RLIBZFS_NONE", "RLIBZFS_FEATURE_READONLY_COMPAT", "RLIBZFS_FEATURE_MOS",
    "RLIBZFS_FEATURE_ACTIVATE_ON_ENABLE", "RLIBZFS_FEATURE_PER_DATASET", "RLIBZFS_FEATURE_NO_UPGRADE", "PropertyType",
    "PropertyClass", "PropertyAttr", "PropertySet", "Type", "Tristate", "rlibzfs", "rlibzfs_open_args",
    "rlibzfs_module_version", "rlibzfs_pool_feature", "rlibzfs_pool_features", "rlibzfs_property_info",
    "rlibzfs_property_infos", "rlibzfs_index_value", "rlibzfs_prop_desc", "rlibzfs_feature_desc", "rlibzfs_names",
    "rlibzfs_nvlist"]

RLIBZFS_ABI_VERSION = 1
"""The version of the library's ABI, which its file name ends with. It rises with a change that a program built with an
older header would not survive.
"""

RLIBZFS_NONE = 2**64 - 1
"""A number that is absent."""

RLIBZFS_FEATURE_READONLY_COMPAT = 1
"""A module without the feature can import a pool in which it is active, read-only."""

RLIBZFS_FEATURE_MOS = 2
"""The feature is needed to read the pool's meta object set."""

RLIBZFS_FEATURE_ACTIVATE_ON_ENABLE = 4
"""Enabling the feature activates it."""

RLIBZFS_FEATURE_PER_DATASET = 8
"""The resources that use the feature are what activate it."""

RLIBZFS_FEATURE_NO_UPGRADE = 16
"""An upgrade of a pool does not enable the feature."""


class PropertyType(IntEnum):
    """How the value of a property is typed."""

    NUMBER = 1
    """A number."""
    STRING = 2
    """Text."""
    INDEX = 3
    """One of a fixed set of names, each of which stands for a number."""


class PropertyClass(IntEnum):
    """The objects that properties belong to."""

    RESOURCE = 1
    """Filesystems, volumes and snapshots."""
    POOL = 2
    """Pools."""
    VDEV = 3
    """Vdevs."""


class PropertyAttr(IntEnum):
    """When a property can be set."""

    DEFAULT = 1
    """At any time, and children do not inherit it."""
    READONLY = 2
    """Never."""
    INHERIT = 3
    """At any time, and children inherit it."""
    ONETIME = 4
    """At creation only. It is inherited when it is not set."""
    ONETIME_DEFAULT = 5
    """At creation only. It takes its default when it is not set."""


class PropertySet(IntEnum):
    """The properties of a named set, which a read can take as they are. They cost what their properties cost, so ask
    for the narrowest one that holds what the program reads.
    """

    FILESYSTEM = 1
    """The properties of a filesystem."""
    FILESYSTEM_READONLY = 2
    """The read-only properties of a filesystem."""
    FILESYSTEM_SNAPSHOT = 3
    """The properties that a snapshot of a filesystem has too."""
    FILESYSTEM_SNAPSHOT_READONLY = 4
    """The read-only properties that a snapshot of a filesystem has too."""
    VOLUME = 5
    """The properties of a volume."""
    VOLUME_READONLY = 6
    """The read-only properties of a volume."""
    VOLUME_SNAPSHOT = 7
    """The properties that a snapshot of a volume has too."""
    VOLUME_SNAPSHOT_READONLY = 8
    """The read-only properties that a snapshot of a volume has too."""
    SPACE = 9
    """The space that a resource uses and has."""
    ENCRYPTION = 10
    """The properties that `encryption` of a resource is made of."""
    POOL = 20
    """The properties of a pool that can be set."""
    POOL_READONLY = 21
    """The read-only properties of a pool."""
    POOL_CLASS_SPACE = 22
    """The space of each allocation class of a pool."""
    POOL_SPACE = 23
    """The space of a pool, with that of each allocation class."""


class Type(IntEnum):
    """The type of a resource or bookmark. A property's description also has the types of pools and vdevs."""

    FILESYSTEM = 1
    """A filesystem."""
    SNAPSHOT = 2
    """A snapshot of a filesystem or volume."""
    VOLUME = 4
    """A volume."""
    POOL = 8
    """A pool."""
    BOOKMARK = 16
    """A bookmark of a filesystem or volume."""
    VDEV = 32
    """A vdev."""


class Tristate(IntEnum):
    """Yes or no, where there can be neither."""

    UNSET = 0
    """Not known, or not given."""
    NO = 1
    """No."""
    YES = 2
    """Yes."""


class rlibzfs(Structure):
    """The ZFS module, which `rlibzfs_open()` opens."""


class rlibzfs_open_args(Structure):
    """How `rlibzfs_open()` sets up the handle."""

    history_prefix: bytes | None
    """What goes in front of each line that a change logs to a pool's history, or NULL for `truenas-rlibzfs: `."""
    no_history: bool
    """Logs nothing to a pool's history."""


class rlibzfs_module_version(Structure):
    """The release of the loaded ZFS module."""

    major: int
    """The first number, such as 2 of `2.4.1-1`."""
    minor: int
    """The second number."""
    patch: int
    """The third number."""
    release: bytes
    """What follows the `-`, such as `1` or `rc2`."""


class rlibzfs_pool_feature(Structure):
    """A pool feature that the loaded module supports."""

    guid: bytes
    """The GUID that pools record, such as `com.delphix:async_destroy`."""
    name: bytes
    """The name, which pool properties have after `feature@`."""
    description: bytes
    """What the feature does."""
    readonly_compatible: bool
    """Whether a module without the feature can import a pool in which it is active, read-only."""
    required_for_mos: bool
    """Whether the feature is needed to read the pool's meta object set."""
    activate_on_enable: bool
    """Whether enabling the feature activates it."""
    per_dataset: bool
    """Whether the resources that use the feature are what activate it."""


class rlibzfs_pool_features(Structure):
    """Pool features."""

    items: _Pointer[rlibzfs_pool_feature]
    """The features."""
    count: int
    """How many there are."""


class rlibzfs_property_info(Structure):
    """What the loaded module says of a property."""

    name: bytes
    """The name."""
    prop_type: int  # PropertyType
    """How the value is typed."""
    default_value: bytes
    """The default value as text, which is empty when there is none."""
    values: bytes
    """The values that the property takes, as `zfs get` describes them, such as `on | off`."""
    readonly: bool
    """Whether the property cannot be set."""
    setonce: bool
    """Whether the property can be set only at creation."""
    visible: bool
    """Whether a listing of every property shows it."""
    datasets: _Pointer[c_char_p]
    """The types of resource that have the property, such as `filesystem`. A pool's or vdev's names none."""
    num_datasets: int
    """How many there are."""


class rlibzfs_property_infos(Structure):
    """What the loaded module says of its properties."""

    items: _Pointer[rlibzfs_property_info]
    """The properties."""
    count: int
    """How many there are."""


class rlibzfs_index_value(Structure):
    """A value of an index property."""

    name: bytes
    """The name."""
    value: int
    """The number that the kernel stores for it."""


class rlibzfs_prop_desc(Structure):
    """What ZFS has registered of a property."""

    name: bytes
    """The name."""
    prop_type: int  # PropertyType
    """How the value is typed."""
    default_number: int
    """The default of a number, or the number of an index property's default value."""
    default_string: bytes | None
    """The default of a string property, or NULL when it has none."""
    attr: int  # PropertyAttr
    """When the property can be set."""
    types: int
    """The types that have the property, as `RLIBZFS_TYPE_*` added up."""
    values: _Pointer[rlibzfs_index_value]
    """The values of an index property. A number can have more than one name, and `zfs` prints the first."""
    num_values: int
    """How many there are."""


class rlibzfs_feature_desc(Structure):
    """What ZFS has registered of a pool feature."""

    guid: bytes
    """The GUID that pools record, such as `com.delphix:async_destroy`."""
    name: bytes
    """The name, which pool properties have after `feature@`."""
    flags: int
    """How the feature behaves, as `RLIBZFS_FEATURE_*` added up."""
    depends: _Pointer[c_char_p]
    """The names of the features that it needs."""
    num_depends: int
    """How many there are."""


class rlibzfs_names(Structure):
    """Names of pools, resources or properties."""

    items: _Pointer[c_char_p]
    """The names."""
    count: int
    """How many there are."""


class rlibzfs_nvlist(Structure):
    """An nvlist in its native encoding, which `nvlist_unpack()` of libnvpair reads."""

    bytes: int | None
    """The packed list, or NULL when there is none. One that nests more than 20 lists deep, which the kernel never
    writes, is left out as well.
    """
    size: int
    """How many bytes it takes."""


rlibzfs_open_args._fields_ = [("history_prefix", c_char_p), ("no_history", c_bool)]
rlibzfs_module_version._fields_ = [("major", c_uint32), ("minor", c_uint32), ("patch", c_uint32),
    ("release", c_char_p)]
rlibzfs_pool_feature._fields_ = [("guid", c_char_p), ("name", c_char_p), ("description", c_char_p),
    ("readonly_compatible", c_bool), ("required_for_mos", c_bool), ("activate_on_enable", c_bool),
    ("per_dataset", c_bool)]
rlibzfs_pool_features._fields_ = [("items", POINTER(rlibzfs_pool_feature)), ("count", c_size_t)]
rlibzfs_property_info._fields_ = [("name", c_char_p), ("prop_type", c_uint), ("default_value", c_char_p),
    ("values", c_char_p), ("readonly", c_bool), ("setonce", c_bool), ("visible", c_bool),
    ("datasets", POINTER(c_char_p)), ("num_datasets", c_size_t)]
rlibzfs_property_infos._fields_ = [("items", POINTER(rlibzfs_property_info)), ("count", c_size_t)]
rlibzfs_index_value._fields_ = [("name", c_char_p), ("value", c_uint64)]
rlibzfs_prop_desc._fields_ = [("name", c_char_p), ("prop_type", c_uint), ("default_number", c_uint64),
    ("default_string", c_char_p), ("attr", c_uint), ("types", c_uint32), ("values", POINTER(rlibzfs_index_value)),
    ("num_values", c_size_t)]
rlibzfs_feature_desc._fields_ = [("guid", c_char_p), ("name", c_char_p), ("flags", c_uint32),
    ("depends", POINTER(c_char_p)), ("num_depends", c_size_t)]
rlibzfs_names._fields_ = [("items", POINTER(c_char_p)), ("count", c_size_t)]
rlibzfs_nvlist._fields_ = [("bytes", c_void_p), ("size", c_size_t)]
