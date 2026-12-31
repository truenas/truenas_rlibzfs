# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Reads and changes ZFS pools and resources with the C library libtruenas_rlibzfs.

`Zfs` has the calls that most programs need. `abi` has the whole C library, for what `Zfs` does not have. Both use the
same names.
"""

from . import abi
from ._call import Failure, Listing, NewProps, Prop, ZfsError, property_set_names
from ._events import Event, EventCalls, HistoryRecord
from ._key import KeyCalls, NewEncryption
from ._pool import (
    CheckpointStats,
    ImportablePool,
    NewDevice,
    NewVdev,
    Pool,
    PoolCalls,
    PoolFeature,
    PoolUpgrade,
    RaidzExpandStats,
    RemovalStats,
    ScanStats,
    check_pool_name,
)
from ._replication import (
    PropertyNotReceived,
    ReceiveSummary,
    ReplicationCalls,
    ReplicationCancel,
    ResumeStream,
    SendProgress,
    SendStatus,
    SendStream,
)
from ._resource import EncryptionInfo, MountOptions, Resource, UserQuota, UserSpace, check_resource_name
from ._snapshot import AllSnapshots, SnapshotCalls, Snapshots, SnapshotTree
from ._vdev import IoClassStats, Vdev, VdevIoStats, VdevStats, clear_vdev_label
from .abi import (
    ActionState,
    Area,
    CheckpointState,
    Code,
    FeatureState,
    Health,
    InheritSource,
    KeyFormat,
    MountXattr,
    PoolScan,
    PoolState,
    PoolStatus,
    PoolTrim,
    PropertySet,
    RebuildState,
    ScanFunc,
    ScanState,
    SnapshotOrder,
    Source,
    Type,
    UserQuotaType,
    ValueType,
    VdevAux,
    VdevClass,
    VdevLayout,
    VdevState,
    WaitActivity,
)

__all__ = [
    "ActionState",
    "AllSnapshots",
    "Area",
    "CheckpointState",
    "CheckpointStats",
    "Code",
    "EncryptionInfo",
    "Event",
    "Failure",
    "FeatureState",
    "Health",
    "HistoryRecord",
    "ImportablePool",
    "InheritSource",
    "IoClassStats",
    "KeyFormat",
    "Listing",
    "MountOptions",
    "MountXattr",
    "NewDevice",
    "NewEncryption",
    "NewProps",
    "NewVdev",
    "Pool",
    "PoolFeature",
    "PoolScan",
    "PoolState",
    "PoolStatus",
    "PoolTrim",
    "PoolUpgrade",
    "Prop",
    "PropertyNotReceived",
    "PropertySet",
    "RaidzExpandStats",
    "RebuildState",
    "ReceiveSummary",
    "RemovalStats",
    "ReplicationCancel",
    "Resource",
    "ResumeStream",
    "ScanFunc",
    "ScanState",
    "ScanStats",
    "SendProgress",
    "SendStatus",
    "SendStream",
    "SnapshotOrder",
    "SnapshotTree",
    "Snapshots",
    "Source",
    "Type",
    "UserQuota",
    "UserQuotaType",
    "UserSpace",
    "ValueType",
    "Vdev",
    "VdevAux",
    "VdevClass",
    "VdevIoStats",
    "VdevLayout",
    "VdevState",
    "VdevStats",
    "WaitActivity",
    "Zfs",
    "ZfsError",
    "abi",
    "check_pool_name",
    "check_resource_name",
    "clear_vdev_label",
    "property_set_names",
]


class Zfs(SnapshotCalls, KeyCalls, PoolCalls, EventCalls, ReplicationCalls):
    """The opened ZFS module, which is closed when nothing refers to it any more.

    A call that has more than one argument takes them by keyword. One that fails raises `ZfsError`. One that lists
    returns an iterator, which reads each item when it is asked for.

    Threads can share a `Zfs`, but only one at a time can use an iterator of it. A child of `fork()` has to open a `Zfs`
    of its own.
    """
