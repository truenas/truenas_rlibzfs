# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
# Made by python/mkabi.py from the C headers. Do not edit it.
"""Why a call failed."""

from __future__ import annotations

from ctypes import POINTER, Structure, c_bool, c_char_p, c_int, c_size_t, c_uint
from enum import IntEnum
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from ctypes import _Pointer

__all__ = ["Area", "Code", "rlibzfs_failure", "rlibzfs_error"]


class Area(IntEnum):
    """What an error is about. A code starts with the name and number of its area, so that `Code.KEY_LOADED`, which is
    503, is in `Area.KEY`, which is 5.
    """

    NONE = 0
    """No call of the thread has failed yet."""
    CALL = 1
    """The call itself: an argument, a system call that it made or a bug in the library."""
    MODULE = 2
    """The ZFS module, which is missing, not supported or not readable."""
    KERNEL = 3
    """A request to the kernel, or its answer."""
    PROPERTY = 4
    """A property or its value."""
    KEY = 5
    """An encryption key."""
    RESOURCE = 6
    """A filesystem, volume, snapshot or hold."""
    MOUNT = 7
    """Mounting and unmounting."""
    POOL = 8
    """A pool."""
    DEVICE = 9
    """A device or another vdev of a pool."""
    IMPORT = 10
    """Searching for pools and importing them."""
    REPLICATION = 11
    """Sending and receiving."""


class Code(IntEnum):
    """Why a call failed. A code keeps its number, and a new reason gets a new one."""

    NONE = 0
    """No call of the thread has failed yet."""
    CALL_ARGUMENT = 100
    """An argument is missing, is not UTF-8 or has a value that its type does not list. `subject` names it."""
    CALL_SYSTEM = 101
    """A system call failed."""
    CALL_BUG = 102
    """The library has a bug, which stopped the call."""
    MODULE_NOT_FOUND = 200
    """The version of the ZFS module cannot be read, which usually means that it is not loaded."""
    MODULE_BAD_VERSION = 201
    """The version of the ZFS module does not parse."""
    MODULE_UNSUPPORTED = 202
    """The loaded module is of a ZFS release that the library does not support."""
    MODULE_UNSUPPORTED_KERNEL = 203
    """The kernel is older than Linux 6.18."""
    MODULE_OPEN = 204
    """The ZFS device cannot be opened."""
    MODULE_SYSFS = 205
    """A sysfs file of the module cannot be read, or holds something unexpected."""
    KERNEL_FAILED = 300
    """The kernel failed the call, and `errnum` says why."""
    KERNEL_ITEMS_FAILED = 301
    """The kernel failed some of the call's items, which `failures` lists."""
    KERNEL_PROGRAM_FAILED = 302
    """A channel program failed."""
    KERNEL_UNSUPPORTED_IOCTL = 303
    """The module does not have the ioctl that the call needs."""
    KERNEL_BAD_IOCTL_ARGS = 304
    """The module refused the arguments of an ioctl."""
    KERNEL_BAD_REPLY = 305
    """The kernel returned something that the library cannot read."""
    KERNEL_BAD_TEXT = 306
    """A name or other text is too long for the kernel."""
    KERNEL_ENCODE = 307
    """The arguments of an ioctl cannot be packed."""
    PROPERTY_UNKNOWN = 400
    """No property has the name."""
    PROPERTY_READONLY = 401
    """The property cannot be set."""
    PROPERTY_CREATION_ONLY = 402
    """The property can be set only when its resource or pool is created."""
    PROPERTY_NOT_INHERITED = 403
    """The property is not inherited."""
    PROPERTY_IMPORT_ONLY = 404
    """The property can be set only when the pool is imported."""
    PROPERTY_NOT_FOR_TYPE = 405
    """The property does not apply to the type of the resource."""
    PROPERTY_NEEDS_NUMBER = 406
    """The property takes a number."""
    PROPERTY_NEEDS_TEXT = 407
    """The property takes text."""
    PROPERTY_NO_SUCH_VALUE = 408
    """The property has no value of the name or number."""
    PROPERTY_TOO_LONG = 409
    """The text is too long for a property."""
    PROPERTY_BAD_VALUE = 410
    """The value breaks a rule of the property."""
    PROPERTY_BLOCK_TOO_LARGE = 411
    """The block size is larger than the pool's largest block."""
    PROPERTY_GIVEN_BY_ARGS = 412
    """Another field of the arguments gives the property."""
    PROPERTY_FROM_STREAM = 413
    """The property comes with the stream that is received."""
    PROPERTY_NOT_FOR_RAW = 414
    """The encryption property cannot be set or excluded for a raw stream."""
    PROPERTY_NOT_FOR_INCREMENTAL = 415
    """The encryption property can only be excluded for an incremental stream."""
    PROPERTY_TOO_LONG_TO_INHERIT = 416
    """The name of the user property is too long for the kernel to mark it inherited."""
    KEY_NOT_ENCRYPTED = 500
    """The resource is not encrypted."""
    KEY_NOT_ENCRYPTION_ROOT = 501
    """The resource is not an encryption root. `failures` names the one whose key it uses."""
    KEY_NOT_GIVEN = 502
    """The `keylocation` is `prompt`, and the call gives no key."""
    KEY_LOADED = 503
    """The key is loaded already."""
    KEY_UNSUPPORTED_LOCATION = 504
    """The location of the key is not a `file:///` URI."""
    KEY_RAW_LENGTH = 505
    """The raw key is not 32 bytes long."""
    KEY_BAD_HEX = 506
    """The hex key is not 64 hex digits."""
    KEY_PASSPHRASE_LENGTH = 507
    """The new passphrase is not 8 to 512 bytes long."""
    KEY_NUL_IN_PASSPHRASE = 508
    """The passphrase holds a NUL byte."""
    KEY_TOO_FEW_ITERATIONS = 509
    """The new passphrase has too few PBKDF2 iterations."""
    KEY_TOO_MANY_ITERATIONS = 510
    """The new passphrase has too many PBKDF2 iterations."""
    KEY_UNUSABLE_ITERATIONS = 511
    """The stored number of PBKDF2 iterations makes no key."""
    KEY_ROOT_DATASET = 512
    """The root dataset of a pool has no parent to inherit a key from."""
    KEY_NOT_LOADED = 513
    """The key of the resource is not loaded."""
    KEY_FILE = 514
    """A key file cannot be read."""
    KEY_SECRET_MEMORY = 515
    """There is no `memfd_secret` memory for a key, which is never put in other memory."""
    KEY_CRYPTO = 516
    """OpenSSL failed."""
    RESOURCE_BAD_NAME = 600
    """The resource cannot have the name. `text` says which rule it breaks."""
    RESOURCE_EXISTS = 601
    """A filesystem or volume has the name already."""
    RESOURCE_IS_POOL = 602
    """The name is a pool's, whose root dataset comes and goes with the pool."""
    RESOURCE_NO_PARENT = 603
    """The parent does not exist."""
    RESOURCE_PARENT_NOT_FILESYSTEM = 604
    """The parent is not a filesystem."""
    RESOURCE_OTHER_POOL = 605
    """The name is not in the same pool as another one of the call."""
    RESOURCE_SAME_RESOURCE = 606
    """The call names two snapshots of one filesystem or volume."""
    RESOURCE_OTHER_RESOURCE = 607
    """The snapshot's new name is of another filesystem or volume."""
    RESOURCE_TAG_TOO_LONG = 608
    """The tag of a hold is 256 bytes or longer."""
    RESOURCE_NO_SUCH_HOLD = 609
    """The snapshot has no hold with the tag."""
    RESOURCE_HAS_DEPENDENTS = 610
    """The resource has the children or snapshots in `failures`, which only a recursive destroy destroys."""
    RESOURCE_HAS_CLONES = 611
    """The snapshots have the clones in `failures`, which only a destroy of clones destroys."""
    RESOURCE_SAME_NAME = 612
    """The new name is the one that the resource has."""
    RESOURCE_BENEATH_ITSELF = 613
    """The new name is beneath the resource itself."""
    RESOURCE_BEING_RECEIVED = 614
    """The filesystem or volume is being received and has no type yet."""
    RESOURCE_NOT_DESTROYED = 615
    """A destroy left the resources in `failures`."""
    RESOURCE_PROMOTE_CONFLICT = 616
    """A snapshot of the clone to promote has the name of one of its origin's. `failures` names it."""
    RESOURCE_MOUNTED = 617
    """What the call would destroy is mounted at the mount points in `failures`, and the call does not unmount it."""
    MOUNT_CANMOUNT_OFF = 700
    """The filesystem has `canmount=off`, and the mount is not forced."""
    MOUNT_REDACTED = 701
    """The resource is redacted, and the mount is not forced."""
    MOUNT_NO_MOUNTPOINT = 702
    """The resource has no `mountpoint` of its own, and the call gives none."""
    MOUNT_BAD_MOUNT_POINT = 703
    """The mount point is not an absolute path, or is `/`."""
    MOUNT_NOT_EMPTY = 704
    """The directory to mount on is not empty, and `overlay` is off."""
    MOUNT_NOT_MOUNTED_AT = 705
    """The resource is not mounted at the mount point."""
    MOUNT_FAILED = 707
    """A filesystem or snapshot could not be mounted."""
    MOUNT_UNMOUNT_FAILED = 708
    """A filesystem or snapshot could not be unmounted."""
    MOUNT_NOT_MOUNTED = 709
    """The change was made, but a filesystem that it mounts could not be mounted."""
    MOUNT_FLAGS = 710
    """The properties were set, but the flags of a mount could not be brought in line with them."""
    MOUNT_TABLE = 711
    """The mount table cannot be read."""
    POOL_BAD_NAME = 800
    """The pool cannot have the name. `text` says which rule it breaks."""
    POOL_NOT_FOUND = 801
    """No imported pool has the name."""
    POOL_NO_STORAGE = 802
    """The pool is given no storage vdev."""
    POOL_NOTHING_TO_ADD = 803
    """The pool is given no vdev to add."""
    POOL_PRUNE_AMOUNT = 804
    """The amount to prune from the dedup table is out of range."""
    POOL_LEGACY_COMPATIBILITY = 805
    """The pool has `compatibility=legacy`, so it is not upgraded."""
    POOL_NO_TRIM_SUPPORT = 806
    """No device of the pool supports trimming."""
    POOL_NOT_TRIMMING = 807
    """No device of the pool has a trim to stop."""
    POOL_VDEV = 808
    """A new vdev is refused. `text` says which one and why."""
    POOL_HISTORY_NOT_LOGGED = 809
    """The change was made, but its line could not be logged to the pool's history."""
    POOL_SCRUBBING = 810
    """A scrub of the pool runs."""
    POOL_SCRUB_PAUSED = 811
    """A scrub of the pool is paused."""
    POOL_ERROR_SCRUBBING = 812
    """An error scrub of the pool runs."""
    POOL_ERROR_SCRUB_PAUSED = 813
    """An error scrub of the pool is paused."""
    POOL_RESILVERING = 814
    """A resilver of the pool runs."""
    POOL_REBUILDING = 815
    """A sequential rebuild of the pool runs."""
    POOL_NOT_SCRUBBING = 816
    """The pool has no scrub to stop."""
    POOL_NEEDS_FEATURE = 817
    """The pool does not have the feature enabled that the one of `failures` names."""
    POOL_MOUNTED = 818
    """Resources of the pool are mounted at the mount points in `failures`, and the call does not unmount them."""
    DEVICE_NOT_FOUND = 900
    """No vdev of the pool has the name."""
    DEVICE_HOT_SPARE = 901
    """The device is a hot spare that is not in use."""
    DEVICE_CACHE = 902
    """The device is a cache device."""
    DEVICE_CACHE_EXPAND = 903
    """The device is a cache device, which cannot grow."""
    DEVICE_TOO_WIDE = 904
    """The device is in a vdev that is full."""
    DEVICE_NOT_REPLACEABLE_BY_ITSELF = 905
    """The device cannot replace itself, since it has no path in UTF-8."""
    DEVICE_POOL_VERSION = 906
    """The pool's version is too old to remove the log device."""
    DEVICE_NUL_IN_PATH = 907
    """The path of the new device holds a NUL byte."""
    DEVICE_LABEL = 908
    """The labels of a device cannot be read or cleared."""
    IMPORT_SEARCH = 1000
    """A search for pools cannot read a path."""
    IMPORT_UNSUPPORTED_VERSION = 1001
    """The pool has an on-disk version that ZFS does not know."""
    IMPORT_UNSUPPORTED_FEATURES = 1002
    """The pool uses the features in `failures`, which the module does not have."""
    IMPORT_OTHER_HOST = 1003
    """Another host had the pool imported last and did not export it. A forced import takes it."""
    IMPORT_ACTIVE_ON_HOST = 1004
    """Another host has the pool imported."""
    IMPORT_NO_HOSTID = 1005
    """The pool has `multihost` on, and this host has no host id."""
    IMPORT_CLAIM_DEVICE_MISSING = 1006
    """The multihost claim could not be written to a device that should be present."""
    IMPORT_CLAIM_WRITE_FAILED = 1007
    """The multihost claim could not be written to a device."""
    IMPORT_MISSING_LOG = 1008
    """The log devices in `failures` are missing."""
    IMPORT_EXISTS = 1009
    """A pool has the name, or the pool is imported already."""
    IMPORT_READ_ONLY_DEVICE = 1010
    """A device of the pool is read-only."""
    IMPORT_DEVICE_IN_USE = 1011
    """A device of the pool is in use."""
    IMPORT_NAME_TOO_LONG = 1012
    """With the pool's new name, a resource's name would be too long."""
    IMPORT_BAD_CONFIG = 1013
    """The kernel cannot use the pool's configuration."""
    IMPORT_FAILED = 1014
    """The kernel failed the import, and `errnum` says why."""
    REPLICATION_IO = 1100
    """The stream could not be read or written."""
    REPLICATION_BAD_STREAM = 1101
    """The stream cannot be received. `text` says why."""
    REPLICATION_NOT_EARLIER = 1102
    """The incremental source is not an earlier snapshot of the same filesystem or volume, or of its origin."""
    REPLICATION_NO_INCREMENTAL_SOURCE = 1103
    """The incremental source does not exist."""
    REPLICATION_MISSING_SNAPSHOT = 1104
    """A filesystem or volume beneath the one sent lacks the snapshot."""
    REPLICATION_NEEDS_RAW = 1105
    """An encrypted filesystem or volume can be sent with its properties only raw."""
    REPLICATION_KEY_NOT_LOADED = 1106
    """The key is not loaded."""
    REPLICATION_NEEDS_LARGE_BLOCKS = 1107
    """The snapshot has large microzaps, which need a stream with large blocks."""
    REPLICATION_HEADER_TOO_LARGE = 1108
    """The stream would have more snapshots and properties than a receive reads."""
    REPLICATION_INTERRUPTED = 1109
    """A signal interrupted the call."""
    REPLICATION_CANCELLED = 1110
    """The replication was cancelled."""
    REPLICATION_INTERMEDIATES_NEED_FROM = 1111
    """A send of intermediate snapshots names no incremental source."""
    REPLICATION_DEPENDENCY_CYCLE = 1112
    """The resources in `failures` each wait for another of them to be sent."""
    REPLICATION_BOOKMARK_WITH_MANY = 1113
    """More than one snapshot cannot be sent from a bookmark."""
    REPLICATION_NOT_SAME_FILESYSTEM = 1114
    """The incremental source of a send of more than one snapshot is of another filesystem or volume."""
    REPLICATION_SNAPSHOT_FOR_MANY = 1115
    """A stream of more than one snapshot cannot be received into a snapshot's name."""
    REPLICATION_ORIGIN_FOR_COMPOUND = 1116
    """A stream of more than one snapshot, or with properties, cannot be received as a clone of an origin."""
    REPLICATION_NO_ORIGIN = 1117
    """The origin does not exist."""
    REPLICATION_NO_CLONE_ORIGIN = 1118
    """The origin of a clone in the stream does not exist here."""
    REPLICATION_NEEDS_FORCE = 1119
    """The target exists, and only a forced receive replaces it."""
    REPLICATION_HAS_SNAPSHOTS = 1120
    """The target has snapshots, which must be destroyed before it is replaced."""
    REPLICATION_VOLUME_OVER_ROOT = 1121
    """A volume cannot replace the root dataset of a pool."""
    REPLICATION_VOLUME_OVER_CHILDREN = 1122
    """A volume cannot replace a filesystem that has children."""
    REPLICATION_RESUME_EXISTS = 1123
    """The target existed before the receive to resume, which only a forced receive resumes."""
    REPLICATION_IS_CLONE = 1124
    """The target is a clone, which must be destroyed before it is replaced."""
    REPLICATION_RAW_OVER_UNENCRYPTED = 1125
    """A raw stream cannot add to a target that is not encrypted."""
    REPLICATION_FORCE_OVER_ENCRYPTED = 1126
    """A forced receive replaces no encrypted target, and none with an encrypted stream."""
    REPLICATION_NO_DESTINATION = 1127
    """The target does not exist, and the stream adds to it."""
    REPLICATION_NO_PARENT = 1128
    """The parent of the target does not exist."""
    REPLICATION_PARENT_NOT_FILESYSTEM = 1129
    """The parent of the target is not a filesystem."""
    REPLICATION_SOURCE_MISMATCH = 1130
    """The target's most recent snapshot is not the stream's incremental source."""
    REPLICATION_MODIFIED = 1131
    """The target changed since its most recent snapshot, which only a forced receive undoes."""
    REPLICATION_EXISTS = 1132
    """The snapshot to receive exists, or the name of the target is taken."""
    REPLICATION_NEW_KEY_FAILED = 1133
    """The encryption key of a raw stream could not be made for the target."""
    REPLICATION_KEY_MISMATCH = 1134
    """The encryption key of a raw stream is not the target's."""
    REPLICATION_EMBEDDED_INTO_ENCRYPTED = 1135
    """A stream with embedded data cannot be received into an encrypted target."""
    REPLICATION_TRUNCATED = 1136
    """The stream ended early. A resumable receive kept what came, and the target's `receive_resume_token` resumes it.
    """
    REPLICATION_CHECKSUM = 1137
    """The stream failed its checksum. A resumable receive kept what came, and the target's `receive_resume_token`
    resumes it.
    """
    REPLICATION_LARGE_BLOCK_MISMATCH = 1138
    """The stream lacks the large blocks that the target was received with."""
    REPLICATION_POOL_NEEDS_UPGRADE = 1139
    """The pool must be upgraded to receive the stream."""
    REPLICATION_CRYPTO_NOT_SUPPORTED = 1140
    """The pool does not support the encryption of the raw stream."""
    REPLICATION_QUOTA_EXCEEDED = 1141
    """The target's quota is exceeded."""
    REPLICATION_IVSET_GUID_MISSING = 1142
    """The source snapshot of a raw incremental stream has no IV set GUID."""
    REPLICATION_IVSET_GUID_MISMATCH = 1143
    """The source snapshot of a raw incremental stream has another IV set GUID than the target's."""
    REPLICATION_SPILL_BLOCK_FLAG_MISSING = 1144
    """The raw stream lacks the flag of spill blocks."""
    REPLICATION_PARTIALLY_COMPLETE = 1145
    """The target holds a receive to resume or abort first."""
    REPLICATION_UNTIDY = 1146
    """The streams were received, but the resources in `failures` could not be destroyed, renamed or promoted to match.
    """
    REPLICATION_NO_RESUMABLE_STATE = 1147
    """The target holds no receive to abort."""
    REPLICATION_BAD_RESUME_TOKEN = 1148
    """The resume token cannot be decoded. `text` says why."""
    REPLICATION_REDACTED_RESUME = 1149
    """The resume token is of a redacted stream."""
    REPLICATION_RESUME_SNAPSHOT_GONE = 1150
    """The snapshot that the resume token is of is gone."""
    REPLICATION_RESUME_SNAPSHOT_CHANGED = 1151
    """The snapshot that the resume token is of is another one now."""
    REPLICATION_RESUME_SOURCE_GONE = 1152
    """The incremental source of the resume token is gone."""


class rlibzfs_failure(Structure):
    """What failed, or stands in the way of the call."""

    name: bytes
    """The name of the resource, property, feature, device or host, or the mount point."""
    errnum: int
    """Why it failed, or 0 when the error's code says so."""
    kind: int  # Type
    """What a destroy left, or 0 for anything else."""
    root_cause: bool
    """Whether a destroy left it for a reason of its own, rather than for another item of the list."""
    holds: _Pointer[c_char_p]
    """The tags of the holds that kept a snapshot from being destroyed."""
    num_holds: int
    """How many tags `holds` has."""
    clones: _Pointer[c_char_p]
    """The clones that kept a snapshot from being destroyed."""
    num_clones: int
    """How many names `clones` has."""
    description: bytes | None
    """What a feature that the module lacks does, or NULL."""


class rlibzfs_error(Structure):
    """What went wrong in a call."""

    errnum: int
    """What the call set `errno` to: a number of `errno.h`, or from 1024 up, one of ZFS's own (`zfs_errno_t`)."""
    area: int  # Area
    """What the error is about."""
    code: int  # Code
    """The reason."""
    change_applied: bool
    """Whether the change that the call asks for was made, and only a later step failed."""
    text: bytes
    """The error as an English sentence, for a log."""
    subject: bytes | None
    """The pool, resource, property, device, file or argument that the error is about, or NULL."""
    failures: _Pointer[rlibzfs_failure]
    """Each item that failed or stands in the way."""
    num_failures: int
    """How many items `failures` has."""


rlibzfs_failure._fields_ = [("name", c_char_p), ("errnum", c_int), ("kind", c_uint), ("root_cause", c_bool),
    ("holds", POINTER(c_char_p)), ("num_holds", c_size_t), ("clones", POINTER(c_char_p)), ("num_clones", c_size_t),
    ("description", c_char_p)]
rlibzfs_error._fields_ = [("errnum", c_int), ("area", c_uint), ("code", c_uint), ("change_applied", c_bool),
    ("text", c_char_p), ("subject", c_char_p), ("failures", POINTER(rlibzfs_failure)), ("num_failures", c_size_t)]
