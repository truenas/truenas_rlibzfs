# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""Pools."""

from __future__ import annotations

from ctypes import POINTER, Structure, c_bool, c_char_p, c_double, c_int, c_size_t, c_uint, c_uint32, c_uint64, c_void_p
from enum import IntEnum
from typing import TYPE_CHECKING

from .base import rlibzfs_nvlist
from .key import rlibzfs_new_encryption
from .props import rlibzfs_new_prop, rlibzfs_props
from .vdev import rlibzfs_vdev, rlibzfs_vdev_name_args

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["RLIBZFS_POOL_CONFIG", "RLIBZFS_POOL_USER_PROPS", "RLIBZFS_POOL_STATUS", "RLIBZFS_POOL_IO_STATS",
    "PoolStatus", "ScanFunc", "ScanState", "CheckpointState", "FeatureState", "VdevLayout", "PoolScan", "PoolTrim",
    "WaitActivity", "rlibzfs_importable_pools", "rlibzfs_pools", "rlibzfs_scan_stats", "rlibzfs_removal_stats",
    "rlibzfs_checkpoint_stats", "rlibzfs_raidz_expand_stats", "rlibzfs_feature_stat", "rlibzfs_pool_config",
    "rlibzfs_pool_status_info", "rlibzfs_pool_feature_state", "rlibzfs_pool", "rlibzfs_pool_args", "rlibzfs_pools_args",
    "rlibzfs_new_device", "rlibzfs_vdev_spec", "rlibzfs_pool_vdevs", "rlibzfs_create_pool_args",
    "rlibzfs_destroy_pool_args", "rlibzfs_importable_pools_args", "rlibzfs_importable_pool", "rlibzfs_import_pool_args",
    "rlibzfs_export_pool_args", "rlibzfs_set_pool_properties_args", "rlibzfs_online_device_args",
    "rlibzfs_offline_device_args", "rlibzfs_clear_pool_errors_args", "rlibzfs_scan_pool_args", "rlibzfs_trim_pool_args",
    "rlibzfs_wait_for_activity_args", "rlibzfs_prune_dedup_table_args", "rlibzfs_upgrade_pool_args",
    "rlibzfs_pool_upgrade", "rlibzfs_add_vdevs_args", "rlibzfs_attach_vdev_args", "rlibzfs_replace_vdev_args"]

RLIBZFS_POOL_CONFIG = 1
"""For `want` and `mask`: the configuration with the statistics of each vdev, the state of each feature and the health.
"""

RLIBZFS_POOL_USER_PROPS = 2
"""For `want` and `mask`: the user properties, whose names hold a colon."""

RLIBZFS_POOL_STATUS = 4
"""For `want` and `mask`: the status that `zpool status` explains. It brings the configuration, and reads the pool's
properties, the host id and the files that the `compatibility` property names.
"""

RLIBZFS_POOL_IO_STATS = 8
"""For `want` and `mask`: the queues and histograms of each vdev's I/O. It brings the configuration."""


class PoolStatus(IntEnum):
    """Why `zpool status` calls a pool out, with the numbers of libzfs's `zpool_status_t`."""

    CORRUPT_CACHE = 0
    """The cache file is corrupt."""
    MISSING_DEV_R = 1
    """A device is missing, and the pool has the redundancy to go on."""
    MISSING_DEV_NR = 2
    """A device is missing, and the pool does not have the redundancy to go on."""
    CORRUPT_LABEL_R = 3
    """A device's label is corrupt, and the pool has the redundancy to go on."""
    CORRUPT_LABEL_NR = 4
    """A device's label is corrupt, and the pool does not have the redundancy to go on."""
    BAD_GUID_SUM = 5
    """The sum of the vdevs' GUIDs does not match the label."""
    CORRUPT_POOL = 6
    """The pool's metadata is corrupt."""
    CORRUPT_DATA = 7
    """The error log has entries."""
    FAILING_DEV = 8
    """A device is degraded or has errors."""
    VERSION_NEWER = 9
    """The pool's version is newer than the module's."""
    HOSTID_MISMATCH = 10
    """Another host used the pool last."""
    HOSTID_ACTIVE = 11
    """Multihost protection found the pool active on another host."""
    HOSTID_REQUIRED = 12
    """Multihost protection needs a host id, and the system has none."""
    IO_FAILURE_WAIT = 13
    """I/O is suspended, and waits for the devices to come back."""
    IO_FAILURE_CONTINUE = 14
    """I/O is suspended, and new writes fail."""
    IO_FAILURE_MMP = 15
    """Multihost protection suspended I/O."""
    BAD_LOG = 16
    """The intent log could not be read."""
    ERRATA = 17
    """The pool has an erratum, which `errata` of its configuration tells."""
    UNSUP_FEAT_READ = 18
    """The pool uses features that the module cannot read."""
    UNSUP_FEAT_WRITE = 19
    """The pool uses features that the module cannot write, so it can only be imported read-only."""
    FAULTED_DEV_R = 20
    """A device is faulted, and the pool has the redundancy to go on."""
    FAULTED_DEV_NR = 21
    """A device is faulted, and the pool does not have the redundancy to go on."""
    VERSION_OLDER = 22
    """The pool's version is older than feature flags."""
    FEAT_DISABLED = 23
    """The pool has not enabled every feature that its `compatibility` property allows."""
    RESILVERING = 24
    """A resilver is running."""
    OFFLINE_DEV = 25
    """A device is offline."""
    REMOVED_DEV = 26
    """A device was removed."""
    REBUILDING = 27
    """A sequential rebuild is running."""
    REBUILD_SCRUB = 28
    """A sequential rebuild finished after the last scrub, so the pool needs one."""
    NON_NATIVE_ASHIFT = 29
    """A vdev's ashift is smaller than the sectors of its device."""
    COMPATIBILITY_ERR = 30
    """The files that the `compatibility` property names could not be read."""
    INCOMPATIBLE_FEAT = 31
    """The pool enabled features that its `compatibility` property does not allow."""
    OK = 32
    """Nothing is wrong."""


class ScanFunc(IntEnum):
    """What a scan does."""

    NONE = 0
    """Nothing."""
    SCRUB = 1
    """A scrub."""
    RESILVER = 2
    """A resilver."""
    ERRORSCRUB = 3
    """A scrub of the blocks in the error log."""


class ScanState(IntEnum):
    """How far a scan, a removal or an expansion got."""

    NONE = 0
    """It never ran."""
    SCANNING = 1
    """It is running."""
    FINISHED = 2
    """It finished."""
    CANCELED = 3
    """It was canceled."""
    ERRORSCRUBBING = 4
    """It is scrubbing the blocks in the error log."""


class CheckpointState(IntEnum):
    """The state of a pool's checkpoint."""

    NONE = 0
    """There is none."""
    EXISTS = 1
    """It exists."""
    DISCARDING = 2
    """It is being discarded."""


class FeatureState(IntEnum):
    """The state of a pool feature."""

    DISABLED = 0
    """The pool has not enabled it."""
    ENABLED = 1
    """The pool enabled it, and nothing uses it yet."""
    ACTIVE = 2
    """Something uses it, so the pool needs it."""


class VdevLayout(IntEnum):
    """How a new vdev uses its devices."""

    DEVICE = 0
    """One device on its own."""
    MIRROR = 1
    """A mirror."""
    RAIDZ1 = 2
    """A RAID-Z that can lose one device."""
    RAIDZ2 = 3
    """A RAID-Z that can lose two devices."""
    RAIDZ3 = 4
    """A RAID-Z that can lose three devices."""
    DRAID1 = 5
    """A dRAID that can lose one device."""
    DRAID2 = 6
    """A dRAID that can lose two devices."""
    DRAID3 = 7
    """A dRAID that can lose three devices."""


class PoolScan(IntEnum):
    """What `rlibzfs_scan_pool()` starts or stops."""

    SCRUB = 1
    """Starts a scrub, or resumes the one that is paused."""
    SCRUB_FROM_LAST_TXG = 2
    """Scrubs what was written since the last scrub ended."""
    ERROR_SCRUB = 3
    """Scrubs the blocks in the error log, or resumes the error scrub that is paused."""
    PAUSE = 4
    """Pauses the scrub or error scrub that is running, if there is one."""
    STOP = 5
    """Stops the scrub or error scrub that is running or paused."""
    RESILVER = 6
    """Resilvers the devices that need it, and starts a resilver that is running over again."""


class PoolTrim(IntEnum):
    """What `rlibzfs_trim_pool()` does."""

    START = 1
    """Trims the free space of each device, from where its trim stopped if that is suspended."""
    SUSPEND = 2
    """Suspends the trims that are running."""
    CANCEL = 3
    """Cancels the trims that are running or suspended."""


class WaitActivity(IntEnum):
    """Something that goes on in a pool."""

    CHECKPOINT_DISCARD = 1
    """The discard of the checkpoint."""
    FREE = 2
    """The freeing of what destroyed resources held."""
    INITIALIZE = 3
    """The initializing of vdevs."""
    REPLACE = 4
    """The replacing of devices."""
    REMOVE = 5
    """The removal of a vdev."""
    RESILVER = 6
    """A resilver."""
    SCRUB = 7
    """A scrub."""
    TRIM = 8
    """The trimming of vdevs."""
    RAIDZ_EXPAND = 9
    """The expansion of a RAID-Z."""


class rlibzfs_importable_pools(Structure):
    """A listing of the pools that a search found."""


class rlibzfs_pools(Structure):
    """A listing of imported pools."""


class rlibzfs_scan_stats(Structure):
    """The last or current scrub or resilver of a pool. Times are in seconds since the epoch."""

    func: int  # ScanFunc
    """What it does."""
    state: int  # ScanState
    """How far it got."""
    percent_done: float
    """How much of a running one is done, in percent as `zpool status` shows it, or -1 when none is running."""
    start_time: int
    """When it started."""
    end_time: int
    """When it ended."""
    to_examine: int
    """Bytes that it has to scan."""
    examined: int
    """Bytes that it found."""
    skipped: int
    """Bytes that it skipped."""
    processed: int
    """Bytes that it repaired or resilvered."""
    errors: int
    """Errors that it met."""
    pass_exam: int
    """Bytes that it found in the current pass."""
    pass_start: int
    """When the current pass started."""
    pass_scrub_pause: int
    """When a paused scrub was paused, or 0."""
    pass_scrub_spent_paused: int
    """Seconds that the scrub was paused in the current pass."""
    pass_issued: int
    """Bytes issued in the current pass."""
    issued: int
    """Bytes issued."""
    error_scrub_func: int  # ScanFunc
    """What the last error scrub did."""
    error_scrub_state: int  # ScanState
    """How far the error scrub got."""
    error_scrub_start: int
    """When the error scrub started."""
    error_scrub_end: int
    """When the error scrub ended."""
    error_scrub_examined: int
    """Error blocks that the error scrub issued I/O for."""
    error_scrub_to_be_examined: int
    """Error blocks that are left to it."""
    pass_error_scrub_pause: int
    """When a paused error scrub was paused, or 0."""


class rlibzfs_removal_stats(Structure):
    """The last or current removal of a top-level vdev. Times are in seconds since the epoch."""

    state: int  # ScanState
    """How far it got."""
    removing_vdev: int
    """The id of the vdev."""
    start_time: int
    """When it started."""
    end_time: int
    """When it ended."""
    to_copy: int
    """Bytes that it has to copy."""
    copied: int
    """Bytes that it copied."""
    mapping_memory: int
    """Bytes of memory that the mappings of every removed vdev take."""


class rlibzfs_checkpoint_stats(Structure):
    """A pool's checkpoint."""

    state: int  # CheckpointState
    """Its state."""
    start_time: int
    """When it was taken or its discard started, in seconds since the epoch."""
    space: int
    """Bytes that it holds."""


class rlibzfs_raidz_expand_stats(Structure):
    """The last or current expansion of a RAID-Z vdev. Times are in seconds since the epoch."""

    state: int  # ScanState
    """How far it got."""
    expanding_vdev: int
    """The id of the vdev."""
    start_time: int
    """When it started."""
    end_time: int
    """When it ended."""
    to_reflow: int
    """Bytes that it has to move."""
    reflowed: int
    """Bytes that it moved."""
    waiting_for_resilver: bool
    """Whether it waits for a resilver."""


class rlibzfs_feature_stat(Structure):
    """How many times a pool uses a feature that it enabled."""

    guid: bytes
    """The feature's GUID."""
    refcount: int
    """How many times it is used. A feature is active unless this is 0."""


class rlibzfs_pool_config(Structure):
    """The configuration of a pool, with the statistics of its vdevs."""

    name: bytes
    """The pool's name."""
    guid: int
    """The pool's GUID."""
    state: int  # PoolState
    """The pool's state."""
    version: int
    """The version on disk, 5000 once the pool has feature flags."""
    txg: int
    """The transaction group that the configuration was written in."""
    hostid: int
    """The id of the host that imported the pool."""
    hostname: bytes | None
    """The name of that host, or NULL."""
    comment: bytes | None
    """The `comment` property, or NULL."""
    compatibility: bytes | None
    """The `compatibility` property, or NULL."""
    bootfs: bytes | None
    """The `bootfs` property of a pool that is not imported, or NULL."""
    timestamp: int
    """When a pool that is not imported was last written to, in seconds since the epoch."""
    errata: int
    """The number of the erratum that the pool has, or 0."""
    error_count: int
    """How many entries the pool's error log has."""
    suspended: int
    """The failure mode that the pool was suspended with, if it is suspended."""
    suspended_reason: int
    """Why the pool was suspended: 1 for I/O errors, 2 for multihost protection."""
    vdev_tree: rlibzfs_vdev
    """The root of the tree of vdevs."""
    spares: _Pointer[rlibzfs_vdev]
    """The hot spares."""
    num_spares: int
    """How many there are."""
    l2cache: _Pointer[rlibzfs_vdev]
    """The cache devices."""
    num_l2cache: int
    """How many there are."""
    scan: _Pointer[rlibzfs_scan_stats]
    """The last or current scrub or resilver, or NULL."""
    removal: _Pointer[rlibzfs_removal_stats]
    """The last or current removal of a top-level vdev, or NULL."""
    checkpoint: _Pointer[rlibzfs_checkpoint_stats]
    """The checkpoint, or NULL."""
    raidz_expand: _Pointer[rlibzfs_raidz_expand_stats]
    """The last or current expansion of a RAID-Z vdev, or NULL."""
    features_for_read: _Pointer[c_char_p]
    """The GUIDs of the features that a module needs to read the pool."""
    num_features_for_read: int
    """How many there are."""
    feature_stats: _Pointer[rlibzfs_feature_stat]
    """How many times each enabled feature is used."""
    num_feature_stats: int
    """How many there are."""
    load_info: rlibzfs_nvlist
    """What the kernel learned while it tried to load a pool that is not imported or that it could not open."""


class rlibzfs_pool_status_info(Structure):
    """A pool's status with what `zpool status` says about it, or `zpool import` about a pool that is not imported."""

    status: int  # PoolStatus
    """The status."""
    msgid: bytes | None
    """The message id, such as `ZFS-8000-8A`, or NULL."""
    is_recoverable_error: bool
    """Whether it reports errors that an administrator can repair without a restore from backup."""
    is_unrecoverable_error: bool
    """Whether it reports errors that take a restore from backup."""
    is_suspended: bool
    """Whether the pool's I/O is suspended."""
    reason: bytes | None
    """Why the pool is called out, or NULL when nothing is said of the status."""
    action: bytes | None
    """What to do about it, or NULL."""
    url: bytes | None
    """The page of the OpenZFS documentation on it, or NULL."""


class rlibzfs_pool_feature_state(Structure):
    """A feature of a pool."""

    name: bytes
    """The feature's name, or the GUID of one that the pool enabled and the library does not know."""
    state: int  # FeatureState
    """Its state."""


class rlibzfs_pool(Structure):
    """An imported pool."""

    name: bytes
    """The name."""
    mask: int
    """The parts of `want` that came, as `RLIBZFS_POOL_*` added up."""
    config: _Pointer[rlibzfs_pool_config]
    """The configuration, or NULL unless `RLIBZFS_POOL_CONFIG` is in `mask`."""
    errnum: int
    """Why the kernel could not open the pool, such as `EIO` for a faulted one, when it still had the configuration to
    return, or 0.
    """
    health: int  # Health
    """The health, which comes with the configuration."""
    props: _Pointer[rlibzfs_props]
    """The properties that were asked for, or NULL when none was or the kernel could not open the pool to read them."""
    status: _Pointer[rlibzfs_pool_status_info]
    """The status, or NULL unless `RLIBZFS_POOL_STATUS` is in `mask`."""
    features: _Pointer[rlibzfs_pool_feature_state]
    """The state of every feature that the library knows or the pool enabled, which comes with the configuration."""
    num_features: int
    """How many there are."""


class rlibzfs_pool_args(Structure):
    """What `rlibzfs_pool()` reads."""

    name: bytes
    """The pool's name. It has to be given."""
    props: _Pointer[c_char_p]
    """The names of the properties to read. Any of them costs the one ioctl that reads them all."""
    num_props: int
    """How many there are."""
    all_props: bool
    """Reads every property, whatever `props` names."""
    want: int
    """What else to read, as `RLIBZFS_POOL_*` added up."""
    vdev_names: rlibzfs_vdev_name_args
    """How to name the vdevs."""


class rlibzfs_pools_args(Structure):
    """What `rlibzfs_pools()` reads of each pool."""

    props: _Pointer[c_char_p]
    """The names of the properties to read, as for `rlibzfs_pool()`."""
    num_props: int
    """How many there are."""
    all_props: bool
    """Reads every property, whatever `props` names."""
    want: int
    """What else to read, as `RLIBZFS_POOL_*` added up."""
    vdev_names: rlibzfs_vdev_name_args
    """How to name the vdevs."""


class rlibzfs_new_device(Structure):
    """A device to make a vdev of."""

    path: bytes
    """Its absolute path. It has to be given."""
    is_file: bool
    """Whether it is a file, which has to exist, rather than a disk or a partition. A whole disk is used as it is, with
    no partition table written.
    """


class rlibzfs_vdev_spec(Structure):
    """A new top-level vdev."""

    layout: int  # VdevLayout
    """How it uses its devices."""
    devices: _Pointer[rlibzfs_new_device]
    """Its devices."""
    num_devices: int
    """How many there are."""
    draid_data: int
    """For a dRAID only, how many devices of a redundancy group hold data, or 0 for what the devices leave after the
    parity and the spares, at most 8.
    """
    draid_spares: int
    """For a dRAID only, how many distributed spares it has, at most 100."""


class rlibzfs_pool_vdevs(Structure):
    """The new vdevs of a pool, by what they hold."""

    storage: _Pointer[rlibzfs_vdev_spec]
    """Those that hold the data. A new pool has to have one."""
    num_storage: int
    """How many there are."""
    log: _Pointer[rlibzfs_vdev_spec]
    """Those of the intent log, each a device or a mirror."""
    num_log: int
    """How many there are."""
    special: _Pointer[rlibzfs_vdev_spec]
    """Those for metadata and small blocks, none a dRAID."""
    num_special: int
    """How many there are."""
    dedup: _Pointer[rlibzfs_vdev_spec]
    """Those for the dedup table, none a dRAID."""
    num_dedup: int
    """How many there are."""
    cache: _Pointer[rlibzfs_new_device]
    """The cache devices."""
    num_cache: int
    """How many there are."""
    spares: _Pointer[rlibzfs_new_device]
    """The hot spares."""
    num_spares: int
    """How many there are."""


class rlibzfs_create_pool_args(Structure):
    """What `rlibzfs_create_pool()` creates."""

    name: bytes
    """The name. It has to be given."""
    vdevs: rlibzfs_pool_vdevs
    """The vdevs."""
    props: _Pointer[rlibzfs_new_prop]
    """The pool properties to set."""
    num_props: int
    """How many there are."""
    features: _Pointer[c_char_p]
    """The names of features to enable, such as `zstd_compress`. Those that the module supports and the `compatibility`
    property allows are enabled without it.
    """
    num_features: int
    """How many there are."""
    disabled_features: _Pointer[c_char_p]
    """The names of features to leave disabled."""
    num_disabled_features: int
    """How many there are."""
    root_props: _Pointer[rlibzfs_new_prop]
    """The properties to set on the root dataset."""
    num_root_props: int
    """How many there are."""
    encryption: _Pointer[rlibzfs_new_encryption]
    """The key that makes the root dataset an encryption root, or NULL for one that is not encrypted."""
    force: bool
    """Skips the checks that the storage vdevs are alike, that each can lose a device unless it is a single one, that a
    mirror has at most 4 devices and a RAID-Z at most 15, and that the special and dedup vdevs can lose a device where
    the storage vdevs can.
    """
    dry_run: bool
    """Checks everything that can be checked without the kernel, and creates nothing."""
    mount: bool
    """Mounts the root dataset where its `mountpoint` says, unless its `canmount` is not `on`."""


class rlibzfs_destroy_pool_args(Structure):
    """What `rlibzfs_destroy_pool()` destroys."""

    name: bytes
    """The pool. It has to be given."""
    unmount: bool
    """Unmounts everything in the pool first. Without it anything mounted fails the call with `Code.POOL_MOUNTED`."""


class rlibzfs_importable_pools_args(Structure):
    """What `rlibzfs_importable_pools()` looks for."""

    paths: _Pointer[c_char_p]
    """The devices and files to look at, and the directories to look at each device and file of, as with `zpool import
    -d`. NULL is for the block devices in the directories that `zpool import -s` searches. A path that does not exist is
    passed over.
    """
    num_paths: int
    """How many there are."""
    cache_file: bytes | None
    """A cache file to find the pools in instead, such as `/etc/zfs/zpool.cache`, or NULL."""
    pool_name: bytes | None
    """The name of the pool to look for, which several pools can share, or NULL for each pool."""
    pool_guid: int
    """The GUID of the pool to look for, or 0."""
    destroyed: bool
    """Finds destroyed pools too. The `state` in the configuration of one is `PoolState.DESTROYED`."""
    vdev_names: rlibzfs_vdev_name_args
    """How to name the vdevs."""


class rlibzfs_importable_pool(Structure):
    """A pool that is not imported."""

    name: bytes
    """The name."""
    guid: int
    """The GUID."""
    config: rlibzfs_pool_config
    """The configuration that the kernel made out when it tried to load the pool, with the state of each vdev. The host
    is the one that last had the pool imported.
    """
    health: int  # Health
    """The health that the pool would have once it is imported."""
    status: rlibzfs_pool_status_info
    """The status, with what `zpool import` says about it and about whether the pool can be imported."""
    object: int | None
    """The library's own form of the pool, which `rlibzfs_import_pool()` uses."""


class rlibzfs_import_pool_args(Structure):
    """What `rlibzfs_import_pool()` imports."""

    pool: _Pointer[rlibzfs_importable_pool]
    """The pool, as `rlibzfs_importable_pools_read()` returned it, before the next read or the close. It has to be
    given.
    """
    new_name: bytes | None
    """The name to give it, or NULL for the one that it has."""
    temporary: bool
    """Gives it `new_name` only until it is exported. Its devices and the cache file keep the name that it had."""
    props: _Pointer[rlibzfs_new_prop]
    """The pool properties to set. `altroot` and `readonly` last until the pool is exported."""
    num_props: int
    """How many there are."""
    features: _Pointer[c_char_p]
    """The names of features to enable, such as `zstd_compress`."""
    num_features: int
    """How many there are."""
    force: bool
    """Imports a pool that another host had imported and did not export. Two hosts that have a pool imported at the same
    time destroy it.
    """
    allow_missing_log: bool
    """Imports a pool whose log devices are missing, without the last seconds of synchronous writes that they can hold.
    """


class rlibzfs_export_pool_args(Structure):
    """What `rlibzfs_export_pool()` exports."""

    name: bytes
    """The pool. It has to be given."""
    unmount: bool
    """Unmounts everything in the pool first. Without it anything mounted fails the call with `Code.POOL_MOUNTED`."""
    force: bool
    """Exports a pool that uses a hot spare it shares with another pool."""


class rlibzfs_set_pool_properties_args(Structure):
    """What `rlibzfs_set_pool_properties()` sets."""

    pool: bytes
    """The pool. It has to be given."""
    props: _Pointer[rlibzfs_new_prop]
    """The properties to set. A property that is given twice takes its last value."""
    num_props: int
    """How many there are."""
    features: _Pointer[c_char_p]
    """The names of features to enable, such as `zstd_compress`."""
    num_features: int
    """How many there are."""


class rlibzfs_online_device_args(Structure):
    """What `rlibzfs_online_device()` brings online."""

    pool: bytes
    """The pool. It has to be given."""
    device: bytes
    """The device. It has to be given."""
    expand: bool
    """Grows the top-level vdev of the device to what its devices hold, as `zpool online -e` does. The partitions of a
    disk are left as they are.
    """


class rlibzfs_offline_device_args(Structure):
    """What `rlibzfs_offline_device()` takes offline."""

    pool: bytes
    """The pool. It has to be given."""
    device: bytes
    """The device. It has to be given."""
    temporary: bool
    """Lets the device come back online when the pool is next imported."""


class rlibzfs_clear_pool_errors_args(Structure):
    """What `rlibzfs_clear_pool_errors()` clears."""

    pool: bytes
    """The pool. It has to be given."""
    device: bytes | None
    """The device, or NULL for every device of the pool. Finding one can block while the pool is suspended."""


class rlibzfs_scan_pool_args(Structure):
    """What `rlibzfs_scan_pool()` scans."""

    pool: bytes
    """The pool. It has to be given."""
    scan: int  # PoolScan
    """What to do. It has to be given."""


class rlibzfs_trim_pool_args(Structure):
    """What `rlibzfs_trim_pool()` trims."""

    pool: bytes
    """The pool. It has to be given."""
    devices: _Pointer[c_char_p]
    """The devices, or none for the whole pool."""
    num_devices: int
    """How many there are."""
    trim: int  # PoolTrim
    """What to do. It has to be given."""
    rate: int
    """For a start only, the most bytes to trim each second on each device, or 0 for no limit. A suspended trim that
    goes on with 0 keeps the limit that it had.
    """
    secure: bool
    """For a start only, has the devices erase what they trim, which few of them can."""


class rlibzfs_wait_for_activity_args(Structure):
    """What `rlibzfs_wait_for_activity()` waits for."""

    pool: bytes
    """The pool. It has to be given."""
    activity: int  # WaitActivity
    """The activity. It has to be given."""
    vdev_guid: int
    """For initializing and trimming only, the GUID of the vdev, or 0 for every vdev."""


class rlibzfs_prune_dedup_table_args(Structure):
    """What `rlibzfs_prune_dedup_table()` prunes, which is given in one of `percentage` and `older_than_days`."""

    pool: bytes
    """The pool. It has to be given."""
    percentage: int
    """The percentage of the unique entries to prune, the oldest first, from 1 to 100."""
    older_than_days: int
    """The age in days from which on a unique entry is pruned, at least 1."""


class rlibzfs_upgrade_pool_args(Structure):
    """What `rlibzfs_upgrade_pool()` upgrades."""

    pool: bytes
    """The pool. It has to be given."""
    dry_run: bool
    """Only works out what there is to upgrade."""


class rlibzfs_pool_upgrade(Structure):
    """What an upgrade changed in a pool, or would change. A pool that has nothing to upgrade has neither."""

    feature_flags: bool
    """Whether the pool moves from an old version to feature flags."""
    features: _Pointer[c_char_p]
    """The names of the features that are enabled."""
    num_features: int
    """How many there are."""


class rlibzfs_add_vdevs_args(Structure):
    """What `rlibzfs_add_vdevs()` adds."""

    pool: bytes
    """The pool. It has to be given."""
    vdevs: rlibzfs_pool_vdevs
    """The vdevs."""
    force: bool
    """Skips the checks that the storage vdevs are like those of the pool, that they are not too wide, that the special
    and dedup vdevs can lose a device where the storage vdevs can, and that the sector size is the pool's.
    """
    dry_run: bool
    """Checks the vdevs against the pool, and adds nothing."""


class rlibzfs_attach_vdev_args(Structure):
    """What `rlibzfs_attach_vdev()` attaches."""

    pool: bytes
    """The pool. It has to be given."""
    device: bytes
    """What to attach to, which is a RAID-Z, a device on its own or one of a mirror. It has to be given."""
    new_device: rlibzfs_new_device
    """The new device."""
    rebuild: bool
    """Copies the data in the order of its blocks and checks it in a scrub afterwards, as `zpool attach -s` does, rather
    than resilver. Only a mirror takes it.
    """
    force: bool
    """Attaches to a mirror that has 4 devices already, or to a RAID-Z that has 15."""


class rlibzfs_replace_vdev_args(Structure):
    """What `rlibzfs_replace_vdev()` replaces."""

    pool: bytes
    """The pool. It has to be given."""
    device: bytes
    """The device to replace. It has to be given."""
    new_device: rlibzfs_new_device
    """The new device. Its path is NULL for the disk or file that is now at the path of the old one."""
    rebuild: bool
    """Copies the data in the order of its blocks, as for `rlibzfs_attach_vdev()`."""


rlibzfs_scan_stats._fields_ = [("func", c_uint), ("state", c_uint), ("percent_done", c_double),
    ("start_time", c_uint64), ("end_time", c_uint64), ("to_examine", c_uint64), ("examined", c_uint64),
    ("skipped", c_uint64), ("processed", c_uint64), ("errors", c_uint64), ("pass_exam", c_uint64),
    ("pass_start", c_uint64), ("pass_scrub_pause", c_uint64), ("pass_scrub_spent_paused", c_uint64),
    ("pass_issued", c_uint64), ("issued", c_uint64), ("error_scrub_func", c_uint), ("error_scrub_state", c_uint),
    ("error_scrub_start", c_uint64), ("error_scrub_end", c_uint64), ("error_scrub_examined", c_uint64),
    ("error_scrub_to_be_examined", c_uint64), ("pass_error_scrub_pause", c_uint64)]
rlibzfs_removal_stats._fields_ = [("state", c_uint), ("removing_vdev", c_uint64), ("start_time", c_uint64),
    ("end_time", c_uint64), ("to_copy", c_uint64), ("copied", c_uint64), ("mapping_memory", c_uint64)]
rlibzfs_checkpoint_stats._fields_ = [("state", c_uint), ("start_time", c_uint64), ("space", c_uint64)]
rlibzfs_raidz_expand_stats._fields_ = [("state", c_uint), ("expanding_vdev", c_uint64), ("start_time", c_uint64),
    ("end_time", c_uint64), ("to_reflow", c_uint64), ("reflowed", c_uint64), ("waiting_for_resilver", c_bool)]
rlibzfs_feature_stat._fields_ = [("guid", c_char_p), ("refcount", c_uint64)]
rlibzfs_pool_config._fields_ = [("name", c_char_p), ("guid", c_uint64), ("state", c_uint), ("version", c_uint64),
    ("txg", c_uint64), ("hostid", c_uint64), ("hostname", c_char_p), ("comment", c_char_p), ("compatibility", c_char_p),
    ("bootfs", c_char_p), ("timestamp", c_uint64), ("errata", c_uint64), ("error_count", c_uint64),
    ("suspended", c_uint64), ("suspended_reason", c_uint64), ("vdev_tree", rlibzfs_vdev),
    ("spares", POINTER(rlibzfs_vdev)), ("num_spares", c_size_t), ("l2cache", POINTER(rlibzfs_vdev)),
    ("num_l2cache", c_size_t), ("scan", POINTER(rlibzfs_scan_stats)), ("removal", POINTER(rlibzfs_removal_stats)),
    ("checkpoint", POINTER(rlibzfs_checkpoint_stats)), ("raidz_expand", POINTER(rlibzfs_raidz_expand_stats)),
    ("features_for_read", POINTER(c_char_p)), ("num_features_for_read", c_size_t),
    ("feature_stats", POINTER(rlibzfs_feature_stat)), ("num_feature_stats", c_size_t), ("load_info", rlibzfs_nvlist)]
rlibzfs_pool_status_info._fields_ = [("status", c_uint), ("msgid", c_char_p), ("is_recoverable_error", c_bool),
    ("is_unrecoverable_error", c_bool), ("is_suspended", c_bool), ("reason", c_char_p), ("action", c_char_p),
    ("url", c_char_p)]
rlibzfs_pool_feature_state._fields_ = [("name", c_char_p), ("state", c_uint)]
rlibzfs_pool._fields_ = [("name", c_char_p), ("mask", c_uint32), ("config", POINTER(rlibzfs_pool_config)),
    ("errnum", c_int), ("health", c_uint), ("props", POINTER(rlibzfs_props)),
    ("status", POINTER(rlibzfs_pool_status_info)), ("features", POINTER(rlibzfs_pool_feature_state)),
    ("num_features", c_size_t)]
rlibzfs_pool_args._fields_ = [("name", c_char_p), ("props", POINTER(c_char_p)), ("num_props", c_size_t),
    ("all_props", c_bool), ("want", c_uint32), ("vdev_names", rlibzfs_vdev_name_args)]
rlibzfs_pools_args._fields_ = [("props", POINTER(c_char_p)), ("num_props", c_size_t), ("all_props", c_bool),
    ("want", c_uint32), ("vdev_names", rlibzfs_vdev_name_args)]
rlibzfs_new_device._fields_ = [("path", c_char_p), ("is_file", c_bool)]
rlibzfs_vdev_spec._fields_ = [("layout", c_uint), ("devices", POINTER(rlibzfs_new_device)),
    ("num_devices", c_size_t), ("draid_data", c_uint64), ("draid_spares", c_uint64)]
rlibzfs_pool_vdevs._fields_ = [("storage", POINTER(rlibzfs_vdev_spec)), ("num_storage", c_size_t),
    ("log", POINTER(rlibzfs_vdev_spec)), ("num_log", c_size_t), ("special", POINTER(rlibzfs_vdev_spec)),
    ("num_special", c_size_t), ("dedup", POINTER(rlibzfs_vdev_spec)), ("num_dedup", c_size_t),
    ("cache", POINTER(rlibzfs_new_device)), ("num_cache", c_size_t), ("spares", POINTER(rlibzfs_new_device)),
    ("num_spares", c_size_t)]
rlibzfs_create_pool_args._fields_ = [("name", c_char_p), ("vdevs", rlibzfs_pool_vdevs),
    ("props", POINTER(rlibzfs_new_prop)), ("num_props", c_size_t), ("features", POINTER(c_char_p)),
    ("num_features", c_size_t), ("disabled_features", POINTER(c_char_p)), ("num_disabled_features", c_size_t),
    ("root_props", POINTER(rlibzfs_new_prop)), ("num_root_props", c_size_t),
    ("encryption", POINTER(rlibzfs_new_encryption)), ("force", c_bool), ("dry_run", c_bool), ("mount", c_bool)]
rlibzfs_destroy_pool_args._fields_ = [("name", c_char_p), ("unmount", c_bool)]
rlibzfs_importable_pools_args._fields_ = [("paths", POINTER(c_char_p)), ("num_paths", c_size_t),
    ("cache_file", c_char_p), ("pool_name", c_char_p), ("pool_guid", c_uint64), ("destroyed", c_bool),
    ("vdev_names", rlibzfs_vdev_name_args)]
rlibzfs_importable_pool._fields_ = [("name", c_char_p), ("guid", c_uint64), ("config", rlibzfs_pool_config),
    ("health", c_uint), ("status", rlibzfs_pool_status_info), ("object", c_void_p)]
rlibzfs_import_pool_args._fields_ = [("pool", POINTER(rlibzfs_importable_pool)), ("new_name", c_char_p),
    ("temporary", c_bool), ("props", POINTER(rlibzfs_new_prop)), ("num_props", c_size_t),
    ("features", POINTER(c_char_p)), ("num_features", c_size_t), ("force", c_bool), ("allow_missing_log", c_bool)]
rlibzfs_export_pool_args._fields_ = [("name", c_char_p), ("unmount", c_bool), ("force", c_bool)]
rlibzfs_set_pool_properties_args._fields_ = [("pool", c_char_p), ("props", POINTER(rlibzfs_new_prop)),
    ("num_props", c_size_t), ("features", POINTER(c_char_p)), ("num_features", c_size_t)]
rlibzfs_online_device_args._fields_ = [("pool", c_char_p), ("device", c_char_p), ("expand", c_bool)]
rlibzfs_offline_device_args._fields_ = [("pool", c_char_p), ("device", c_char_p), ("temporary", c_bool)]
rlibzfs_clear_pool_errors_args._fields_ = [("pool", c_char_p), ("device", c_char_p)]
rlibzfs_scan_pool_args._fields_ = [("pool", c_char_p), ("scan", c_uint)]
rlibzfs_trim_pool_args._fields_ = [("pool", c_char_p), ("devices", POINTER(c_char_p)), ("num_devices", c_size_t),
    ("trim", c_uint), ("rate", c_uint64), ("secure", c_bool)]
rlibzfs_wait_for_activity_args._fields_ = [("pool", c_char_p), ("activity", c_uint), ("vdev_guid", c_uint64)]
rlibzfs_prune_dedup_table_args._fields_ = [("pool", c_char_p), ("percentage", c_uint32),
    ("older_than_days", c_uint64)]
rlibzfs_upgrade_pool_args._fields_ = [("pool", c_char_p), ("dry_run", c_bool)]
rlibzfs_pool_upgrade._fields_ = [("feature_flags", c_bool), ("features", POINTER(c_char_p)),
    ("num_features", c_size_t)]
rlibzfs_add_vdevs_args._fields_ = [("pool", c_char_p), ("vdevs", rlibzfs_pool_vdevs), ("force", c_bool),
    ("dry_run", c_bool)]
rlibzfs_attach_vdev_args._fields_ = [("pool", c_char_p), ("device", c_char_p), ("new_device", rlibzfs_new_device),
    ("rebuild", c_bool), ("force", c_bool)]
rlibzfs_replace_vdev_args._fields_ = [("pool", c_char_p), ("device", c_char_p), ("new_device", rlibzfs_new_device),
    ("rebuild", c_bool)]
