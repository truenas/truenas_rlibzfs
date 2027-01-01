// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! What `rlibzfs_last_error()` tells of a call that failed.

use std::ffi::{OsStr, c_char, c_int};
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::{io, iter, ptr};

use truenas_rlibzfs::{
    DestroyFailure, DeviceRefusal, Errno, Error, ImportError, KeyRefusal, PoolRefusal, PropertyRefusal,
    ReplicationError, ResourceRefusal, Vdev, VdevNameArgs, truenas_zfs_ioctl,
};

use crate::block::Arena;
use crate::call::Fail;
use crate::give::{Give, array};
use crate::tables::rlibzfs_type;

/// What an error is about. A code starts with the name and number of its area, so that `RLIBZFS_E_KEY_LOADED`, which is
/// 503, is in `RLIBZFS_AREA_KEY`, which is 5.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum rlibzfs_area {
    /// No call of the thread has failed yet.
    RLIBZFS_AREA_NONE = 0,
    /// The call itself: an argument, a system call that it made or a bug in the library.
    RLIBZFS_AREA_CALL = 1,
    /// The ZFS module, which is missing, not supported or not readable.
    RLIBZFS_AREA_MODULE = 2,
    /// A request to the kernel, or its answer.
    RLIBZFS_AREA_KERNEL = 3,
    /// A property or its value.
    RLIBZFS_AREA_PROPERTY = 4,
    /// An encryption key.
    RLIBZFS_AREA_KEY = 5,
    /// A filesystem, volume, snapshot or hold.
    RLIBZFS_AREA_RESOURCE = 6,
    /// Mounting and unmounting.
    RLIBZFS_AREA_MOUNT = 7,
    /// A pool.
    RLIBZFS_AREA_POOL = 8,
    /// A device or another vdev of a pool.
    RLIBZFS_AREA_DEVICE = 9,
    /// Searching for pools and importing them.
    RLIBZFS_AREA_IMPORT = 10,
    /// Sending and receiving.
    RLIBZFS_AREA_REPLICATION = 11,
}

/// Why a call failed. A code keeps its number, and a new reason gets a new one.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum rlibzfs_code {
    /// No call of the thread has failed yet.
    RLIBZFS_E_NONE = 0,

    /// An argument is missing, is not UTF-8 or has a value that its type does not list. `subject` names it.
    RLIBZFS_E_CALL_ARGUMENT = 100,
    /// A system call failed.
    RLIBZFS_E_CALL_SYSTEM = 101,
    /// The library has a bug, which stopped the call.
    RLIBZFS_E_CALL_BUG = 102,

    /// The version of the ZFS module cannot be read, which usually means that it is not loaded.
    RLIBZFS_E_MODULE_NOT_FOUND = 200,
    /// The version of the ZFS module does not parse.
    RLIBZFS_E_MODULE_BAD_VERSION = 201,
    /// The loaded module is of a ZFS release that the library does not support.
    RLIBZFS_E_MODULE_UNSUPPORTED = 202,
    /// The kernel is older than Linux 6.18.
    RLIBZFS_E_MODULE_UNSUPPORTED_KERNEL = 203,
    /// The ZFS device cannot be opened.
    RLIBZFS_E_MODULE_OPEN = 204,
    /// A sysfs file of the module cannot be read, or holds something unexpected.
    RLIBZFS_E_MODULE_SYSFS = 205,

    /// The kernel failed the call, and `errnum` says why.
    RLIBZFS_E_KERNEL_FAILED = 300,
    /// The kernel failed some of the call's items, which `failures` lists.
    RLIBZFS_E_KERNEL_ITEMS_FAILED = 301,
    /// A channel program failed.
    RLIBZFS_E_KERNEL_PROGRAM_FAILED = 302,
    /// The module does not have the ioctl that the call needs.
    RLIBZFS_E_KERNEL_UNSUPPORTED_IOCTL = 303,
    /// The module refused the arguments of an ioctl.
    RLIBZFS_E_KERNEL_BAD_IOCTL_ARGS = 304,
    /// The kernel returned something that the library cannot read.
    RLIBZFS_E_KERNEL_BAD_REPLY = 305,
    /// A name or other text is too long for the kernel.
    RLIBZFS_E_KERNEL_BAD_TEXT = 306,
    /// The arguments of an ioctl cannot be packed.
    RLIBZFS_E_KERNEL_ENCODE = 307,

    /// No property has the name.
    RLIBZFS_E_PROPERTY_UNKNOWN = 400,
    /// The property cannot be set.
    RLIBZFS_E_PROPERTY_READONLY = 401,
    /// The property can be set only when its resource or pool is created.
    RLIBZFS_E_PROPERTY_CREATION_ONLY = 402,
    /// The property is not inherited.
    RLIBZFS_E_PROPERTY_NOT_INHERITED = 403,
    /// The property can be set only when the pool is imported.
    RLIBZFS_E_PROPERTY_IMPORT_ONLY = 404,
    /// The property does not apply to the type of the resource.
    RLIBZFS_E_PROPERTY_NOT_FOR_TYPE = 405,
    /// The property takes a number.
    RLIBZFS_E_PROPERTY_NEEDS_NUMBER = 406,
    /// The property takes text.
    RLIBZFS_E_PROPERTY_NEEDS_TEXT = 407,
    /// The property has no value of the name or number.
    RLIBZFS_E_PROPERTY_NO_SUCH_VALUE = 408,
    /// The text is too long for a property.
    RLIBZFS_E_PROPERTY_TOO_LONG = 409,
    /// The value breaks a rule of the property.
    RLIBZFS_E_PROPERTY_BAD_VALUE = 410,
    /// The block size is larger than the pool's largest block.
    RLIBZFS_E_PROPERTY_BLOCK_TOO_LARGE = 411,
    /// Another field of the arguments gives the property.
    RLIBZFS_E_PROPERTY_GIVEN_BY_ARGS = 412,
    /// The property comes with the stream that is received.
    RLIBZFS_E_PROPERTY_FROM_STREAM = 413,
    /// The encryption property cannot be set or excluded for a raw stream.
    RLIBZFS_E_PROPERTY_NOT_FOR_RAW = 414,
    /// The encryption property can only be excluded for an incremental stream.
    RLIBZFS_E_PROPERTY_NOT_FOR_INCREMENTAL = 415,
    /// The name of the user property is too long for the kernel to mark it inherited.
    RLIBZFS_E_PROPERTY_TOO_LONG_TO_INHERIT = 416,

    /// The resource is not encrypted.
    RLIBZFS_E_KEY_NOT_ENCRYPTED = 500,
    /// The resource is not an encryption root. `failures` names the one whose key it uses.
    RLIBZFS_E_KEY_NOT_ENCRYPTION_ROOT = 501,
    /// The `keylocation` is `prompt`, and the call gives no key.
    RLIBZFS_E_KEY_NOT_GIVEN = 502,
    /// The key is loaded already.
    RLIBZFS_E_KEY_LOADED = 503,
    /// The location of the key is not a `file:///` URI.
    RLIBZFS_E_KEY_UNSUPPORTED_LOCATION = 504,
    /// The raw key is not 32 bytes long.
    RLIBZFS_E_KEY_RAW_LENGTH = 505,
    /// The hex key is not 64 hex digits.
    RLIBZFS_E_KEY_BAD_HEX = 506,
    /// The new passphrase is not 8 to 512 bytes long.
    RLIBZFS_E_KEY_PASSPHRASE_LENGTH = 507,
    /// The passphrase holds a NUL byte.
    RLIBZFS_E_KEY_NUL_IN_PASSPHRASE = 508,
    /// The new passphrase has too few PBKDF2 iterations.
    RLIBZFS_E_KEY_TOO_FEW_ITERATIONS = 509,
    /// The new passphrase has too many PBKDF2 iterations.
    RLIBZFS_E_KEY_TOO_MANY_ITERATIONS = 510,
    /// The stored number of PBKDF2 iterations makes no key.
    RLIBZFS_E_KEY_UNUSABLE_ITERATIONS = 511,
    /// The root dataset of a pool has no parent to inherit a key from.
    RLIBZFS_E_KEY_ROOT_DATASET = 512,
    /// The key of the resource is not loaded.
    RLIBZFS_E_KEY_NOT_LOADED = 513,
    /// A key file cannot be read.
    RLIBZFS_E_KEY_FILE = 514,
    /// There is no `memfd_secret` memory for a key, which is never put in other memory.
    RLIBZFS_E_KEY_SECRET_MEMORY = 515,
    /// OpenSSL failed.
    RLIBZFS_E_KEY_CRYPTO = 516,

    /// The resource cannot have the name. `text` says which rule it breaks.
    RLIBZFS_E_RESOURCE_BAD_NAME = 600,
    /// A filesystem or volume has the name already.
    RLIBZFS_E_RESOURCE_EXISTS = 601,
    /// The name is a pool's, whose root dataset comes and goes with the pool.
    RLIBZFS_E_RESOURCE_IS_POOL = 602,
    /// The parent does not exist.
    RLIBZFS_E_RESOURCE_NO_PARENT = 603,
    /// The parent is not a filesystem.
    RLIBZFS_E_RESOURCE_PARENT_NOT_FILESYSTEM = 604,
    /// The name is not in the same pool as another one of the call.
    RLIBZFS_E_RESOURCE_OTHER_POOL = 605,
    /// The call names two snapshots of one filesystem or volume.
    RLIBZFS_E_RESOURCE_SAME_RESOURCE = 606,
    /// The snapshot's new name is of another filesystem or volume.
    RLIBZFS_E_RESOURCE_OTHER_RESOURCE = 607,
    /// The tag of a hold is 256 bytes or longer.
    RLIBZFS_E_RESOURCE_TAG_TOO_LONG = 608,
    /// The snapshot has no hold with the tag.
    RLIBZFS_E_RESOURCE_NO_SUCH_HOLD = 609,
    /// The resource has the children or snapshots in `failures`, which only a recursive destroy destroys.
    RLIBZFS_E_RESOURCE_HAS_DEPENDENTS = 610,
    /// The snapshots have the clones in `failures`, which only a destroy of clones destroys.
    RLIBZFS_E_RESOURCE_HAS_CLONES = 611,
    /// The new name is the one that the resource has.
    RLIBZFS_E_RESOURCE_SAME_NAME = 612,
    /// The new name is beneath the resource itself.
    RLIBZFS_E_RESOURCE_BENEATH_ITSELF = 613,
    /// The filesystem or volume is being received and has no type yet.
    RLIBZFS_E_RESOURCE_BEING_RECEIVED = 614,
    /// A destroy left the resources in `failures`.
    RLIBZFS_E_RESOURCE_NOT_DESTROYED = 615,
    /// A snapshot of the clone to promote has the name of one of its origin's. `failures` names it.
    RLIBZFS_E_RESOURCE_PROMOTE_CONFLICT = 616,
    /// What the call would destroy is mounted at the mount points in `failures`, and the call does not unmount it.
    RLIBZFS_E_RESOURCE_MOUNTED = 617,

    /// The filesystem has `canmount=off`, and the mount is not forced.
    RLIBZFS_E_MOUNT_CANMOUNT_OFF = 700,
    /// The resource is redacted, and the mount is not forced.
    RLIBZFS_E_MOUNT_REDACTED = 701,
    /// The resource has no `mountpoint` of its own, and the call gives none.
    RLIBZFS_E_MOUNT_NO_MOUNTPOINT = 702,
    /// The mount point is not an absolute path, or is `/`.
    RLIBZFS_E_MOUNT_BAD_MOUNT_POINT = 703,
    /// The directory to mount on is not empty, and `overlay` is off.
    RLIBZFS_E_MOUNT_NOT_EMPTY = 704,
    /// The resource is not mounted at the mount point.
    RLIBZFS_E_MOUNT_NOT_MOUNTED_AT = 705,
    /// A filesystem or snapshot could not be mounted.
    RLIBZFS_E_MOUNT_FAILED = 707,
    /// A filesystem or snapshot could not be unmounted.
    RLIBZFS_E_MOUNT_UNMOUNT_FAILED = 708,
    /// The change was made, but a filesystem that it mounts could not be mounted.
    RLIBZFS_E_MOUNT_NOT_MOUNTED = 709,
    /// The properties were set, but the flags of a mount could not be brought in line with them.
    RLIBZFS_E_MOUNT_FLAGS = 710,
    /// The mount table cannot be read.
    RLIBZFS_E_MOUNT_TABLE = 711,

    /// The pool cannot have the name. `text` says which rule it breaks.
    RLIBZFS_E_POOL_BAD_NAME = 800,
    /// No imported pool has the name.
    RLIBZFS_E_POOL_NOT_FOUND = 801,
    /// The pool is given no storage vdev.
    RLIBZFS_E_POOL_NO_STORAGE = 802,
    /// The pool is given no vdev to add.
    RLIBZFS_E_POOL_NOTHING_TO_ADD = 803,
    /// The amount to prune from the dedup table is out of range.
    RLIBZFS_E_POOL_PRUNE_AMOUNT = 804,
    /// The pool has `compatibility=legacy`, so it is not upgraded.
    RLIBZFS_E_POOL_LEGACY_COMPATIBILITY = 805,
    /// No device of the pool supports trimming.
    RLIBZFS_E_POOL_NO_TRIM_SUPPORT = 806,
    /// No device of the pool has a trim to stop.
    RLIBZFS_E_POOL_NOT_TRIMMING = 807,
    /// A new vdev is refused. `text` says which one and why.
    RLIBZFS_E_POOL_VDEV = 808,
    /// The change was made, but its line could not be logged to the pool's history.
    RLIBZFS_E_POOL_HISTORY_NOT_LOGGED = 809,
    /// A scrub of the pool runs.
    RLIBZFS_E_POOL_SCRUBBING = 810,
    /// A scrub of the pool is paused.
    RLIBZFS_E_POOL_SCRUB_PAUSED = 811,
    /// An error scrub of the pool runs.
    RLIBZFS_E_POOL_ERROR_SCRUBBING = 812,
    /// An error scrub of the pool is paused.
    RLIBZFS_E_POOL_ERROR_SCRUB_PAUSED = 813,
    /// A resilver of the pool runs.
    RLIBZFS_E_POOL_RESILVERING = 814,
    /// A sequential rebuild of the pool runs.
    RLIBZFS_E_POOL_REBUILDING = 815,
    /// The pool has no scrub to stop.
    RLIBZFS_E_POOL_NOT_SCRUBBING = 816,
    /// The pool does not have the feature enabled that the one of `failures` names.
    RLIBZFS_E_POOL_NEEDS_FEATURE = 817,
    /// Resources of the pool are mounted at the mount points in `failures`, and the call does not unmount them.
    RLIBZFS_E_POOL_MOUNTED = 818,

    /// No vdev of the pool has the name.
    RLIBZFS_E_DEVICE_NOT_FOUND = 900,
    /// The device is a hot spare that is not in use.
    RLIBZFS_E_DEVICE_HOT_SPARE = 901,
    /// The device is a cache device.
    RLIBZFS_E_DEVICE_CACHE = 902,
    /// The device is a cache device, which cannot grow.
    RLIBZFS_E_DEVICE_CACHE_EXPAND = 903,
    /// The device is in a vdev that is full.
    RLIBZFS_E_DEVICE_TOO_WIDE = 904,
    /// The device cannot replace itself, since it has no path in UTF-8.
    RLIBZFS_E_DEVICE_NOT_REPLACEABLE_BY_ITSELF = 905,
    /// The pool's version is too old to remove the log device.
    RLIBZFS_E_DEVICE_POOL_VERSION = 906,
    /// The path of the new device holds a NUL byte.
    RLIBZFS_E_DEVICE_NUL_IN_PATH = 907,
    /// The labels of a device cannot be read or cleared.
    RLIBZFS_E_DEVICE_LABEL = 908,

    /// A search for pools cannot read a path.
    RLIBZFS_E_IMPORT_SEARCH = 1000,
    /// The pool has an on-disk version that ZFS does not know.
    RLIBZFS_E_IMPORT_UNSUPPORTED_VERSION = 1001,
    /// The pool uses the features in `failures`, which the module does not have.
    RLIBZFS_E_IMPORT_UNSUPPORTED_FEATURES = 1002,
    /// Another host had the pool imported last and did not export it. A forced import takes it.
    RLIBZFS_E_IMPORT_OTHER_HOST = 1003,
    /// Another host has the pool imported.
    RLIBZFS_E_IMPORT_ACTIVE_ON_HOST = 1004,
    /// The pool has `multihost` on, and this host has no host id.
    RLIBZFS_E_IMPORT_NO_HOSTID = 1005,
    /// The multihost claim could not be written to a device that should be present.
    RLIBZFS_E_IMPORT_CLAIM_DEVICE_MISSING = 1006,
    /// The multihost claim could not be written to a device.
    RLIBZFS_E_IMPORT_CLAIM_WRITE_FAILED = 1007,
    /// The log devices in `failures` are missing.
    RLIBZFS_E_IMPORT_MISSING_LOG = 1008,
    /// A pool has the name, or the pool is imported already.
    RLIBZFS_E_IMPORT_EXISTS = 1009,
    /// A device of the pool is read-only.
    RLIBZFS_E_IMPORT_READ_ONLY_DEVICE = 1010,
    /// A device of the pool is in use.
    RLIBZFS_E_IMPORT_DEVICE_IN_USE = 1011,
    /// With the pool's new name, a resource's name would be too long.
    RLIBZFS_E_IMPORT_NAME_TOO_LONG = 1012,
    /// The kernel cannot use the pool's configuration.
    RLIBZFS_E_IMPORT_BAD_CONFIG = 1013,
    /// The kernel failed the import, and `errnum` says why.
    RLIBZFS_E_IMPORT_FAILED = 1014,

    /// The stream could not be read or written.
    RLIBZFS_E_REPLICATION_IO = 1100,
    /// The stream cannot be received. `text` says why.
    RLIBZFS_E_REPLICATION_BAD_STREAM = 1101,
    /// The incremental source is not an earlier snapshot of the same filesystem or volume, or of its origin.
    RLIBZFS_E_REPLICATION_NOT_EARLIER = 1102,
    /// The incremental source does not exist.
    RLIBZFS_E_REPLICATION_NO_INCREMENTAL_SOURCE = 1103,
    /// A filesystem or volume beneath the one sent lacks the snapshot.
    RLIBZFS_E_REPLICATION_MISSING_SNAPSHOT = 1104,
    /// An encrypted filesystem or volume can be sent with its properties only raw.
    RLIBZFS_E_REPLICATION_NEEDS_RAW = 1105,
    /// The key is not loaded.
    RLIBZFS_E_REPLICATION_KEY_NOT_LOADED = 1106,
    /// The snapshot has large microzaps, which need a stream with large blocks.
    RLIBZFS_E_REPLICATION_NEEDS_LARGE_BLOCKS = 1107,
    /// The stream would have more snapshots and properties than a receive reads.
    RLIBZFS_E_REPLICATION_HEADER_TOO_LARGE = 1108,
    /// A signal interrupted the call.
    RLIBZFS_E_REPLICATION_INTERRUPTED = 1109,
    /// The replication was cancelled.
    RLIBZFS_E_REPLICATION_CANCELLED = 1110,
    /// A send of intermediate snapshots names no incremental source.
    RLIBZFS_E_REPLICATION_INTERMEDIATES_NEED_FROM = 1111,
    /// The resources in `failures` each wait for another of them to be sent.
    RLIBZFS_E_REPLICATION_DEPENDENCY_CYCLE = 1112,
    /// More than one snapshot cannot be sent from a bookmark.
    RLIBZFS_E_REPLICATION_BOOKMARK_WITH_MANY = 1113,
    /// The incremental source of a send of more than one snapshot is of another filesystem or volume.
    RLIBZFS_E_REPLICATION_NOT_SAME_FILESYSTEM = 1114,
    /// A stream of more than one snapshot cannot be received into a snapshot's name.
    RLIBZFS_E_REPLICATION_SNAPSHOT_FOR_MANY = 1115,
    /// A stream of more than one snapshot, or with properties, cannot be received as a clone of an origin.
    RLIBZFS_E_REPLICATION_ORIGIN_FOR_COMPOUND = 1116,
    /// The origin does not exist.
    RLIBZFS_E_REPLICATION_NO_ORIGIN = 1117,
    /// The origin of a clone in the stream does not exist here.
    RLIBZFS_E_REPLICATION_NO_CLONE_ORIGIN = 1118,
    /// The target exists, and only a forced receive replaces it.
    RLIBZFS_E_REPLICATION_NEEDS_FORCE = 1119,
    /// The target has snapshots, which must be destroyed before it is replaced.
    RLIBZFS_E_REPLICATION_HAS_SNAPSHOTS = 1120,
    /// A volume cannot replace the root dataset of a pool.
    RLIBZFS_E_REPLICATION_VOLUME_OVER_ROOT = 1121,
    /// A volume cannot replace a filesystem that has children.
    RLIBZFS_E_REPLICATION_VOLUME_OVER_CHILDREN = 1122,
    /// The target existed before the receive to resume, which only a forced receive resumes.
    RLIBZFS_E_REPLICATION_RESUME_EXISTS = 1123,
    /// The target is a clone, which must be destroyed before it is replaced.
    RLIBZFS_E_REPLICATION_IS_CLONE = 1124,
    /// A raw stream cannot add to a target that is not encrypted.
    RLIBZFS_E_REPLICATION_RAW_OVER_UNENCRYPTED = 1125,
    /// A forced receive replaces no encrypted target, and none with an encrypted stream.
    RLIBZFS_E_REPLICATION_FORCE_OVER_ENCRYPTED = 1126,
    /// The target does not exist, and the stream adds to it.
    RLIBZFS_E_REPLICATION_NO_DESTINATION = 1127,
    /// The parent of the target does not exist.
    RLIBZFS_E_REPLICATION_NO_PARENT = 1128,
    /// The parent of the target is not a filesystem.
    RLIBZFS_E_REPLICATION_PARENT_NOT_FILESYSTEM = 1129,
    /// The target's most recent snapshot is not the stream's incremental source.
    RLIBZFS_E_REPLICATION_SOURCE_MISMATCH = 1130,
    /// The target changed since its most recent snapshot, which only a forced receive undoes.
    RLIBZFS_E_REPLICATION_MODIFIED = 1131,
    /// The snapshot to receive exists, or the name of the target is taken.
    RLIBZFS_E_REPLICATION_EXISTS = 1132,
    /// The encryption key of a raw stream could not be made for the target.
    RLIBZFS_E_REPLICATION_NEW_KEY_FAILED = 1133,
    /// The encryption key of a raw stream is not the target's.
    RLIBZFS_E_REPLICATION_KEY_MISMATCH = 1134,
    /// A stream with embedded data cannot be received into an encrypted target.
    RLIBZFS_E_REPLICATION_EMBEDDED_INTO_ENCRYPTED = 1135,
    /// The stream ended early. A resumable receive kept what came, and the target's `receive_resume_token` resumes it.
    RLIBZFS_E_REPLICATION_TRUNCATED = 1136,
    /// The stream failed its checksum. A resumable receive kept what came, and the target's `receive_resume_token`
    /// resumes it.
    RLIBZFS_E_REPLICATION_CHECKSUM = 1137,
    /// The stream lacks the large blocks that the target was received with.
    RLIBZFS_E_REPLICATION_LARGE_BLOCK_MISMATCH = 1138,
    /// The pool must be upgraded to receive the stream.
    RLIBZFS_E_REPLICATION_POOL_NEEDS_UPGRADE = 1139,
    /// The pool does not support the encryption of the raw stream.
    RLIBZFS_E_REPLICATION_CRYPTO_NOT_SUPPORTED = 1140,
    /// The target's quota is exceeded.
    RLIBZFS_E_REPLICATION_QUOTA_EXCEEDED = 1141,
    /// The source snapshot of a raw incremental stream has no IV set GUID.
    RLIBZFS_E_REPLICATION_IVSET_GUID_MISSING = 1142,
    /// The source snapshot of a raw incremental stream has another IV set GUID than the target's.
    RLIBZFS_E_REPLICATION_IVSET_GUID_MISMATCH = 1143,
    /// The raw stream lacks the flag of spill blocks.
    RLIBZFS_E_REPLICATION_SPILL_BLOCK_FLAG_MISSING = 1144,
    /// The target holds a receive to resume or abort first.
    RLIBZFS_E_REPLICATION_PARTIALLY_COMPLETE = 1145,
    /// The streams were received, but the resources in `failures` could not be destroyed, renamed or promoted to match.
    RLIBZFS_E_REPLICATION_UNTIDY = 1146,
    /// The target holds no receive to abort.
    RLIBZFS_E_REPLICATION_NO_RESUMABLE_STATE = 1147,
    /// The resume token cannot be decoded. `text` says why.
    RLIBZFS_E_REPLICATION_BAD_RESUME_TOKEN = 1148,
    /// The resume token is of a redacted stream.
    RLIBZFS_E_REPLICATION_REDACTED_RESUME = 1149,
    /// The snapshot that the resume token is of is gone.
    RLIBZFS_E_REPLICATION_RESUME_SNAPSHOT_GONE = 1150,
    /// The snapshot that the resume token is of is another one now.
    RLIBZFS_E_REPLICATION_RESUME_SNAPSHOT_CHANGED = 1151,
    /// The incremental source of the resume token is gone.
    RLIBZFS_E_REPLICATION_RESUME_SOURCE_GONE = 1152,
}

impl rlibzfs_code {
    fn area(self) -> rlibzfs_area {
        use rlibzfs_area::*;
        match self as u32 / 100 {
            0 => RLIBZFS_AREA_NONE,
            1 => RLIBZFS_AREA_CALL,
            2 => RLIBZFS_AREA_MODULE,
            3 => RLIBZFS_AREA_KERNEL,
            4 => RLIBZFS_AREA_PROPERTY,
            5 => RLIBZFS_AREA_KEY,
            6 => RLIBZFS_AREA_RESOURCE,
            7 => RLIBZFS_AREA_MOUNT,
            8 => RLIBZFS_AREA_POOL,
            9 => RLIBZFS_AREA_DEVICE,
            10 => RLIBZFS_AREA_IMPORT,
            _ => RLIBZFS_AREA_REPLICATION,
        }
    }
}

/// What failed, or stands in the way of the call.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_failure {
    /// The name of the resource, property, feature, device or host, or the mount point.
    pub name: *const c_char,
    /// Why it failed, or 0 when the error's code says so.
    pub errnum: c_int,
    /// What a destroy left, or 0 for anything else.
    pub kind: MaybeUninit<rlibzfs_type>,
    /// Whether a destroy left it for a reason of its own, rather than for another item of the list.
    pub root_cause: bool,
    /// The tags of the holds that kept a snapshot from being destroyed.
    pub holds: *const *const c_char,
    /// How many tags `holds` has.
    pub num_holds: usize,
    /// The clones that kept a snapshot from being destroyed.
    pub clones: *const *const c_char,
    /// How many names `clones` has.
    pub num_clones: usize,
    /// What a feature that the module lacks does, or NULL.
    pub description: *const c_char,
}

/// What went wrong in a call.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_error {
    /// What the call set `errno` to: a number of `errno.h`, or from 1024 up, one of ZFS's own (`zfs_errno_t`).
    pub errnum: c_int,
    /// What the error is about.
    pub area: rlibzfs_area,
    /// The reason.
    pub code: rlibzfs_code,
    /// Whether the change that the call asks for was made, and only a later step failed.
    pub change_applied: bool,
    /// The error as an English sentence, for a log.
    pub text: *const c_char,
    /// The pool, resource, property, device, file or argument that the error is about, or NULL.
    pub subject: *const c_char,
    /// Each item that failed or stands in the way.
    pub failures: *const rlibzfs_failure,
    /// How many items `failures` has.
    pub num_failures: usize,
}

// SAFETY: the pointers of the one static error are NULL or to a literal.
unsafe impl Sync for rlibzfs_error {}

pub(crate) static NO_ERROR: rlibzfs_error = rlibzfs_error {
    errnum: 0,
    area: rlibzfs_area::RLIBZFS_AREA_NONE,
    code: rlibzfs_code::RLIBZFS_E_NONE,
    change_applied: false,
    text: c"no call of this thread has failed".as_ptr(),
    subject: ptr::null(),
    failures: ptr::null(),
    num_failures: 0,
};

/// One of the items that an error lists.
enum Item<'a> {
    Name(&'a str),
    Failed(&'a str, Errno),
    Left(&'a DestroyFailure, bool),
    Feature(&'a str, &'a str),
    Device(&'a Vdev),
    MountPoint(&'a Path),
}

impl Give for Item<'_> {
    type C = rlibzfs_failure;

    fn give(&self, arena: &mut Arena) -> rlibzfs_failure {
        let name = match *self {
            Self::Name(name) | Self::Failed(name, _) | Self::Feature(name, _) => name.give(arena),
            Self::Left(DestroyFailure { name, .. }, _) => name.give(arena),
            Self::Device(vdev) => vdev.name(&VdevNameArgs::default()).give(arena),
            Self::MountPoint(point) => point.give(arena),
        };
        let mut item = rlibzfs_failure {
            name,
            errnum: 0,
            kind: MaybeUninit::zeroed(),
            root_cause: false,
            holds: ptr::null(),
            num_holds: 0,
            clones: ptr::null(),
            num_clones: 0,
            description: ptr::null(),
        };
        match *self {
            Self::Name(_) | Self::Device(_) | Self::MountPoint(_) => {}
            Self::Failed(_, errno) => item.errnum = errno.0,
            Self::Left(failure, root_cause) => {
                let DestroyFailure {
                    name: _,
                    kind,
                    errno,
                    holds,
                    clones,
                } = failure;
                item.errnum = errno.0;
                item.kind = MaybeUninit::new(kind.give(arena));
                item.root_cause = root_cause;
                (item.holds, item.num_holds) = array(holds, arena);
                (item.clones, item.num_clones) = array(clones, arena);
            }
            Self::Feature(_, description) => item.description = description.give(arena),
        }
        item
    }
}

/// The parts of an error that a program can act on.
struct About<'a> {
    code: rlibzfs_code,
    subject: Option<&'a OsStr>,
    items: Vec<Item<'a>>,
}

impl<'a> About<'a> {
    fn new(code: rlibzfs_code) -> Self {
        Self {
            code,
            subject: None,
            items: Vec::new(),
        }
    }

    fn of(self, subject: &'a (impl AsRef<OsStr> + ?Sized)) -> Self {
        Self {
            subject: Some(subject.as_ref()),
            ..self
        }
    }

    fn naming(self, names: impl IntoIterator<Item = &'a String>) -> Self {
        let items = names.into_iter().map(|name| Item::Name(name)).collect();
        Self { items, ..self }
    }

    fn mounted_at(self, points: &'a [PathBuf]) -> Self {
        let items = points.iter().map(|point| Item::MountPoint(point)).collect();
        Self { items, ..self }
    }
}

fn library(error: &Error) -> About<'_> {
    use rlibzfs_code::*;
    match error {
        Error::Ioctl(error) => ioctl(error),
        Error::NoSuchPool(pool) => About::new(RLIBZFS_E_POOL_NOT_FOUND).of(pool),
        Error::Mounts(_) => About::new(RLIBZFS_E_MOUNT_TABLE),
        Error::BeingReceived(resource) => About::new(RLIBZFS_E_RESOURCE_BEING_RECEIVED).of(resource),
        Error::BadReply { .. } => About::new(RLIBZFS_E_KERNEL_BAD_REPLY),
        Error::PropertyRefused { property, reason } => About::new(property_code(reason)).of(property),
        Error::MountFlags { mount_point, .. } => About::new(RLIBZFS_E_MOUNT_FLAGS).of(mount_point),
        Error::KeyRefused { resource, reason } => key(reason).of(resource),
        Error::Mount { resource, .. } => About::new(RLIBZFS_E_MOUNT_FAILED).of(resource),
        Error::Unmount { resource, .. } => About::new(RLIBZFS_E_MOUNT_UNMOUNT_FAILED).of(resource),
        Error::NotMounted { resource, .. } => About::new(RLIBZFS_E_MOUNT_NOT_MOUNTED).of(resource),
        Error::NotDestroyed { resource, failures } => {
            let causes = error.root_causes();
            let is_cause = |failure| causes.iter().any(|cause| ptr::eq(*cause, failure));
            About {
                items: failures.iter().map(|f| Item::Left(f, is_cause(f))).collect(),
                ..About::new(RLIBZFS_E_RESOURCE_NOT_DESTROYED).of(resource)
            }
        }
        Error::ResourceRefused { resource, reason } => resource_refusal(reason).of(resource),
        Error::PoolRefused { pool, reason } => pool_refusal(reason).of(pool),
        Error::DeviceRefused { device, reason, .. } => About::new(device_code(reason)).of(device),
        Error::Import { pool, reason } => import(reason).of(pool),
        Error::PoolSearch { path, .. } => About::new(RLIBZFS_E_IMPORT_SEARCH).of(path),
        Error::Label(_) => About::new(RLIBZFS_E_DEVICE_LABEL),
        Error::KeyFile { path, .. } => About::new(RLIBZFS_E_KEY_FILE).of(path),
        Error::SecretMemory(_) => About::new(RLIBZFS_E_KEY_SECRET_MEMORY),
        Error::Crypto(_) => About::new(RLIBZFS_E_KEY_CRYPTO),
        Error::Replication { resource, reason } => replication(reason).of(resource),
        Error::HistoryNotLogged { .. } => About::new(RLIBZFS_E_POOL_HISTORY_NOT_LOGGED),
    }
}

fn ioctl(error: &truenas_zfs_ioctl::Error) -> About<'_> {
    use rlibzfs_code::*;
    use truenas_zfs_ioctl::Error;
    match error {
        Error::NoModule { path, .. } => About::new(RLIBZFS_E_MODULE_NOT_FOUND).of(path),
        Error::BadVersion(version) => About::new(RLIBZFS_E_MODULE_BAD_VERSION).of(version),
        Error::UnsupportedModule(_) => About::new(RLIBZFS_E_MODULE_UNSUPPORTED),
        Error::UnsupportedKernel(release) => About::new(RLIBZFS_E_MODULE_UNSUPPORTED_KERNEL).of(release),
        Error::Open { path, .. } => About::new(RLIBZFS_E_MODULE_OPEN).of(path),
        Error::Sysfs { path, .. } => About::new(RLIBZFS_E_MODULE_SYSFS).of(path),
        Error::BadName(name) => About::new(RLIBZFS_E_KERNEL_BAD_TEXT).of(name),
        Error::Encode { .. } => About::new(RLIBZFS_E_KERNEL_ENCODE),
        Error::Decode { .. } | Error::BadReply { .. } => About::new(RLIBZFS_E_KERNEL_BAD_REPLY),
        Error::Unsupported(_) => About::new(RLIBZFS_E_KERNEL_UNSUPPORTED_IOCTL),
        Error::BadArgs { .. } => About::new(RLIBZFS_E_KERNEL_BAD_IOCTL_ARGS),
        Error::Failed { .. } => About::new(RLIBZFS_E_KERNEL_FAILED),
        Error::SecretMemory(_) => About::new(RLIBZFS_E_KEY_SECRET_MEMORY),
        Error::ItemsFailed { failed, .. } => About {
            items: failed.iter().map(|(name, errno)| Item::Failed(name, *errno)).collect(),
            ..About::new(RLIBZFS_E_KERNEL_ITEMS_FAILED)
        },
        Error::PromoteConflict { snapshot } => About::new(RLIBZFS_E_RESOURCE_PROMOTE_CONFLICT).naming([snapshot]),
        Error::ProgramFailed { .. } => About::new(RLIBZFS_E_KERNEL_PROGRAM_FAILED),
        Error::ImportFailed { .. } => About::new(RLIBZFS_E_IMPORT_FAILED),
    }
}

fn property_code(reason: &PropertyRefusal) -> rlibzfs_code {
    use rlibzfs_code::*;
    match reason {
        PropertyRefusal::Unknown => RLIBZFS_E_PROPERTY_UNKNOWN,
        PropertyRefusal::Readonly => RLIBZFS_E_PROPERTY_READONLY,
        PropertyRefusal::CreationOnly => RLIBZFS_E_PROPERTY_CREATION_ONLY,
        PropertyRefusal::NotInherited => RLIBZFS_E_PROPERTY_NOT_INHERITED,
        PropertyRefusal::ImportOnly => RLIBZFS_E_PROPERTY_IMPORT_ONLY,
        PropertyRefusal::NotFor(_) => RLIBZFS_E_PROPERTY_NOT_FOR_TYPE,
        PropertyRefusal::NeedsNumber => RLIBZFS_E_PROPERTY_NEEDS_NUMBER,
        PropertyRefusal::NeedsText => RLIBZFS_E_PROPERTY_NEEDS_TEXT,
        PropertyRefusal::NoSuchValue => RLIBZFS_E_PROPERTY_NO_SUCH_VALUE,
        PropertyRefusal::TooLong => RLIBZFS_E_PROPERTY_TOO_LONG,
        PropertyRefusal::BadValue(_) => RLIBZFS_E_PROPERTY_BAD_VALUE,
        PropertyRefusal::BlockTooLarge { .. } => RLIBZFS_E_PROPERTY_BLOCK_TOO_LARGE,
        PropertyRefusal::GivenByArgs => RLIBZFS_E_PROPERTY_GIVEN_BY_ARGS,
        PropertyRefusal::FromStream => RLIBZFS_E_PROPERTY_FROM_STREAM,
        PropertyRefusal::NotForRaw => RLIBZFS_E_PROPERTY_NOT_FOR_RAW,
        PropertyRefusal::NotForIncremental => RLIBZFS_E_PROPERTY_NOT_FOR_INCREMENTAL,
        PropertyRefusal::TooLongToInherit => RLIBZFS_E_PROPERTY_TOO_LONG_TO_INHERIT,
    }
}

fn key(reason: &KeyRefusal) -> About<'_> {
    use rlibzfs_code::*;
    About::new(match reason {
        KeyRefusal::NotEncrypted => RLIBZFS_E_KEY_NOT_ENCRYPTED,
        KeyRefusal::NotEncryptionRoot(root) => return About::new(RLIBZFS_E_KEY_NOT_ENCRYPTION_ROOT).naming([root]),
        KeyRefusal::NoKeyGiven => RLIBZFS_E_KEY_NOT_GIVEN,
        KeyRefusal::KeyLoaded => RLIBZFS_E_KEY_LOADED,
        KeyRefusal::UnsupportedLocation(_) => RLIBZFS_E_KEY_UNSUPPORTED_LOCATION,
        KeyRefusal::RawKeyLength => RLIBZFS_E_KEY_RAW_LENGTH,
        KeyRefusal::BadHexKey => RLIBZFS_E_KEY_BAD_HEX,
        KeyRefusal::PassphraseLength => RLIBZFS_E_KEY_PASSPHRASE_LENGTH,
        KeyRefusal::NulInPassphrase => RLIBZFS_E_KEY_NUL_IN_PASSPHRASE,
        KeyRefusal::TooFewIterations => RLIBZFS_E_KEY_TOO_FEW_ITERATIONS,
        KeyRefusal::TooManyIterations => RLIBZFS_E_KEY_TOO_MANY_ITERATIONS,
        KeyRefusal::UnusableIterations(_) => RLIBZFS_E_KEY_UNUSABLE_ITERATIONS,
        KeyRefusal::RootDataset => RLIBZFS_E_KEY_ROOT_DATASET,
    })
}

fn resource_refusal(reason: &ResourceRefusal) -> About<'_> {
    use rlibzfs_code::*;
    let named = |code, name| About::new(code).naming([name]);
    match reason {
        ResourceRefusal::Exists => About::new(RLIBZFS_E_RESOURCE_EXISTS),
        ResourceRefusal::IsPool => About::new(RLIBZFS_E_RESOURCE_IS_POOL),
        ResourceRefusal::NoParent(parent) => named(RLIBZFS_E_RESOURCE_NO_PARENT, parent),
        ResourceRefusal::ParentNotFilesystem(parent) => named(RLIBZFS_E_RESOURCE_PARENT_NOT_FILESYSTEM, parent),
        ResourceRefusal::BadName(_) => About::new(RLIBZFS_E_RESOURCE_BAD_NAME),
        ResourceRefusal::OtherPool(other) => named(RLIBZFS_E_RESOURCE_OTHER_POOL, other),
        ResourceRefusal::SameResource(other) => named(RLIBZFS_E_RESOURCE_SAME_RESOURCE, other),
        ResourceRefusal::OtherResource(resource) => named(RLIBZFS_E_RESOURCE_OTHER_RESOURCE, resource),
        ResourceRefusal::TagTooLong => About::new(RLIBZFS_E_RESOURCE_TAG_TOO_LONG),
        ResourceRefusal::NoSuchHold(_) => About::new(RLIBZFS_E_RESOURCE_NO_SUCH_HOLD),
        ResourceRefusal::CanmountOff => About::new(RLIBZFS_E_MOUNT_CANMOUNT_OFF),
        ResourceRefusal::Redacted => About::new(RLIBZFS_E_MOUNT_REDACTED),
        ResourceRefusal::NoMountpoint(_) => About::new(RLIBZFS_E_MOUNT_NO_MOUNTPOINT),
        ResourceRefusal::BadMountPoint(_) => About::new(RLIBZFS_E_MOUNT_BAD_MOUNT_POINT),
        ResourceRefusal::KeyNotLoaded => About::new(RLIBZFS_E_KEY_NOT_LOADED),
        ResourceRefusal::NotEmpty(directory) => named(RLIBZFS_E_MOUNT_NOT_EMPTY, directory),
        ResourceRefusal::NotMountedAt(_) => About::new(RLIBZFS_E_MOUNT_NOT_MOUNTED_AT),
        ResourceRefusal::HasDependents(names) => About::new(RLIBZFS_E_RESOURCE_HAS_DEPENDENTS).naming(names),
        ResourceRefusal::HasClones(names) => About::new(RLIBZFS_E_RESOURCE_HAS_CLONES).naming(names),
        ResourceRefusal::Mounted(points) => About::new(RLIBZFS_E_RESOURCE_MOUNTED).mounted_at(points),
        ResourceRefusal::SameName => About::new(RLIBZFS_E_RESOURCE_SAME_NAME),
        ResourceRefusal::BeneathItself(resource) => named(RLIBZFS_E_RESOURCE_BENEATH_ITSELF, resource),
    }
}

fn pool_refusal(reason: &PoolRefusal) -> About<'_> {
    use rlibzfs_code::*;
    About::new(match reason {
        PoolRefusal::BadName(_) => RLIBZFS_E_POOL_BAD_NAME,
        PoolRefusal::NoStorage => RLIBZFS_E_POOL_NO_STORAGE,
        PoolRefusal::NothingToAdd => RLIBZFS_E_POOL_NOTHING_TO_ADD,
        PoolRefusal::PruneAmount => RLIBZFS_E_POOL_PRUNE_AMOUNT,
        PoolRefusal::LegacyCompatibility => RLIBZFS_E_POOL_LEGACY_COMPATIBILITY,
        PoolRefusal::NoTrimSupport => RLIBZFS_E_POOL_NO_TRIM_SUPPORT,
        PoolRefusal::NotTrimming => RLIBZFS_E_POOL_NOT_TRIMMING,
        PoolRefusal::Scrubbing => RLIBZFS_E_POOL_SCRUBBING,
        PoolRefusal::ScrubPaused => RLIBZFS_E_POOL_SCRUB_PAUSED,
        PoolRefusal::ErrorScrubbing => RLIBZFS_E_POOL_ERROR_SCRUBBING,
        PoolRefusal::ErrorScrubPaused => RLIBZFS_E_POOL_ERROR_SCRUB_PAUSED,
        PoolRefusal::Resilvering => RLIBZFS_E_POOL_RESILVERING,
        PoolRefusal::Rebuilding => RLIBZFS_E_POOL_REBUILDING,
        PoolRefusal::NotScrubbing => RLIBZFS_E_POOL_NOT_SCRUBBING,
        PoolRefusal::NeedsFeature(feature) => {
            return About {
                items: vec![Item::Name(feature)],
                ..About::new(RLIBZFS_E_POOL_NEEDS_FEATURE)
            };
        }
        PoolRefusal::Mounted(points) => return About::new(RLIBZFS_E_POOL_MOUNTED).mounted_at(points),
        PoolRefusal::Vdev { .. } => RLIBZFS_E_POOL_VDEV,
    })
}

fn device_code(reason: &DeviceRefusal) -> rlibzfs_code {
    use rlibzfs_code::*;
    match reason {
        DeviceRefusal::NotFound => RLIBZFS_E_DEVICE_NOT_FOUND,
        DeviceRefusal::HotSpare => RLIBZFS_E_DEVICE_HOT_SPARE,
        DeviceRefusal::CacheDevice => RLIBZFS_E_DEVICE_CACHE,
        DeviceRefusal::CacheExpand => RLIBZFS_E_DEVICE_CACHE_EXPAND,
        DeviceRefusal::TooWide { .. } => RLIBZFS_E_DEVICE_TOO_WIDE,
        DeviceRefusal::NotReplaceableByItself => RLIBZFS_E_DEVICE_NOT_REPLACEABLE_BY_ITSELF,
        DeviceRefusal::PoolVersion { .. } => RLIBZFS_E_DEVICE_POOL_VERSION,
        DeviceRefusal::NulInPath => RLIBZFS_E_DEVICE_NUL_IN_PATH,
    }
}

fn import(reason: &ImportError) -> About<'_> {
    use rlibzfs_code::*;
    About::new(match reason {
        ImportError::UnsupportedVersion(_) => RLIBZFS_E_IMPORT_UNSUPPORTED_VERSION,
        ImportError::UnsupportedFeatures { features, .. } => {
            return About {
                items: features.iter().map(|(guid, what)| Item::Feature(guid, what)).collect(),
                ..About::new(RLIBZFS_E_IMPORT_UNSUPPORTED_FEATURES)
            };
        }
        ImportError::OtherHost { hostname, .. } => {
            return About::new(RLIBZFS_E_IMPORT_OTHER_HOST).naming(hostname);
        }
        ImportError::ActiveOnHost { hostname, .. } => {
            return About::new(RLIBZFS_E_IMPORT_ACTIVE_ON_HOST).naming(hostname);
        }
        ImportError::NoHostid => RLIBZFS_E_IMPORT_NO_HOSTID,
        ImportError::ClaimDeviceMissing => RLIBZFS_E_IMPORT_CLAIM_DEVICE_MISSING,
        ImportError::ClaimWriteFailed => RLIBZFS_E_IMPORT_CLAIM_WRITE_FAILED,
        ImportError::MissingLog(vdevs) => {
            let devices = vdevs.iter().flat_map(Vdev::iter).filter(|vdev| vdev.is_leaf());
            return About {
                items: devices.map(Item::Device).collect(),
                ..About::new(RLIBZFS_E_IMPORT_MISSING_LOG)
            };
        }
        ImportError::Exists => RLIBZFS_E_IMPORT_EXISTS,
        ImportError::ReadOnlyDevice => RLIBZFS_E_IMPORT_READ_ONLY_DEVICE,
        ImportError::DeviceInUse => RLIBZFS_E_IMPORT_DEVICE_IN_USE,
        ImportError::NameTooLong => RLIBZFS_E_IMPORT_NAME_TOO_LONG,
        ImportError::BadConfig => RLIBZFS_E_IMPORT_BAD_CONFIG,
        ImportError::Failed { .. } => RLIBZFS_E_IMPORT_FAILED,
    })
}

fn replication(reason: &ReplicationError) -> About<'_> {
    use ReplicationError as R;
    use rlibzfs_code::*;
    let named = |code, name| About::new(code).naming([name]);
    match reason {
        R::Io(_) => About::new(RLIBZFS_E_REPLICATION_IO),
        R::BadStream(_) => About::new(RLIBZFS_E_REPLICATION_BAD_STREAM),
        R::NotEarlier(from) => named(RLIBZFS_E_REPLICATION_NOT_EARLIER, from),
        R::NoIncrementalSource(from) => named(RLIBZFS_E_REPLICATION_NO_INCREMENTAL_SOURCE, from),
        R::MissingSnapshot(snapshot) => named(RLIBZFS_E_REPLICATION_MISSING_SNAPSHOT, snapshot),
        R::NeedsRaw(resource) => named(RLIBZFS_E_REPLICATION_NEEDS_RAW, resource),
        R::KeyNotLoaded(resource) => named(RLIBZFS_E_REPLICATION_KEY_NOT_LOADED, resource),
        R::NeedsLargeBlocks => About::new(RLIBZFS_E_REPLICATION_NEEDS_LARGE_BLOCKS),
        R::HeaderTooLarge(_) => About::new(RLIBZFS_E_REPLICATION_HEADER_TOO_LARGE),
        R::Interrupted => About::new(RLIBZFS_E_REPLICATION_INTERRUPTED),
        R::Cancelled => About::new(RLIBZFS_E_REPLICATION_CANCELLED),
        R::IntermediatesNeedFrom => About::new(RLIBZFS_E_REPLICATION_INTERMEDIATES_NEED_FROM),
        R::DependencyCycle(names) => About::new(RLIBZFS_E_REPLICATION_DEPENDENCY_CYCLE).naming(names),
        R::BookmarkWithMany(from) => named(RLIBZFS_E_REPLICATION_BOOKMARK_WITH_MANY, from),
        R::NotSameFilesystem(from) => named(RLIBZFS_E_REPLICATION_NOT_SAME_FILESYSTEM, from),
        R::SnapshotForMany => About::new(RLIBZFS_E_REPLICATION_SNAPSHOT_FOR_MANY),
        R::OriginForCompound => About::new(RLIBZFS_E_REPLICATION_ORIGIN_FOR_COMPOUND),
        R::NoOrigin(origin) => named(RLIBZFS_E_REPLICATION_NO_ORIGIN, origin),
        R::NoCloneOrigin(clone) => named(RLIBZFS_E_REPLICATION_NO_CLONE_ORIGIN, clone),
        R::NeedsForce(resource) => named(RLIBZFS_E_REPLICATION_NEEDS_FORCE, resource),
        R::HasSnapshots(snapshot) => named(RLIBZFS_E_REPLICATION_HAS_SNAPSHOTS, snapshot),
        R::VolumeOverRoot(resource) => named(RLIBZFS_E_REPLICATION_VOLUME_OVER_ROOT, resource),
        R::VolumeOverChildren(child) => named(RLIBZFS_E_REPLICATION_VOLUME_OVER_CHILDREN, child),
        R::ResumeExists(resource) => named(RLIBZFS_E_REPLICATION_RESUME_EXISTS, resource),
        R::IsClone(resource) => named(RLIBZFS_E_REPLICATION_IS_CLONE, resource),
        R::RawOverUnencrypted(resource) => named(RLIBZFS_E_REPLICATION_RAW_OVER_UNENCRYPTED, resource),
        R::ForceOverEncrypted(resource) => named(RLIBZFS_E_REPLICATION_FORCE_OVER_ENCRYPTED, resource),
        R::NoDestination(resource) => named(RLIBZFS_E_REPLICATION_NO_DESTINATION, resource),
        R::NoParent(parent) => named(RLIBZFS_E_REPLICATION_NO_PARENT, parent),
        R::ParentNotFilesystem(parent) => named(RLIBZFS_E_REPLICATION_PARENT_NOT_FILESYSTEM, parent),
        R::SourceMismatch(resource) => named(RLIBZFS_E_REPLICATION_SOURCE_MISMATCH, resource),
        R::Modified(resource) => named(RLIBZFS_E_REPLICATION_MODIFIED, resource),
        R::Exists(name) => named(RLIBZFS_E_REPLICATION_EXISTS, name),
        R::NewKeyFailed(resource) => named(RLIBZFS_E_REPLICATION_NEW_KEY_FAILED, resource),
        R::KeyMismatch(resource) => named(RLIBZFS_E_REPLICATION_KEY_MISMATCH, resource),
        R::EmbeddedIntoEncrypted(resource) => named(RLIBZFS_E_REPLICATION_EMBEDDED_INTO_ENCRYPTED, resource),
        R::Incomplete { snapshot, checksum, .. } => match checksum {
            true => named(RLIBZFS_E_REPLICATION_CHECKSUM, snapshot),
            false => named(RLIBZFS_E_REPLICATION_TRUNCATED, snapshot),
        },
        R::LargeBlockMismatch => About::new(RLIBZFS_E_REPLICATION_LARGE_BLOCK_MISMATCH),
        R::PoolNeedsUpgrade => About::new(RLIBZFS_E_REPLICATION_POOL_NEEDS_UPGRADE),
        R::CryptoNotSupported => About::new(RLIBZFS_E_REPLICATION_CRYPTO_NOT_SUPPORTED),
        R::QuotaExceeded(resource) => named(RLIBZFS_E_REPLICATION_QUOTA_EXCEEDED, resource),
        R::IvsetGuidMissing => About::new(RLIBZFS_E_REPLICATION_IVSET_GUID_MISSING),
        R::IvsetGuidMismatch => About::new(RLIBZFS_E_REPLICATION_IVSET_GUID_MISMATCH),
        R::SpillBlockFlagMissing => About::new(RLIBZFS_E_REPLICATION_SPILL_BLOCK_FLAG_MISSING),
        R::PartiallyComplete(resource) => named(RLIBZFS_E_REPLICATION_PARTIALLY_COMPLETE, resource),
        R::Untidy(names) => About::new(RLIBZFS_E_REPLICATION_UNTIDY).naming(names),
        R::NoResumableState(resource) => named(RLIBZFS_E_REPLICATION_NO_RESUMABLE_STATE, resource),
        R::BadResumeToken(_) => About::new(RLIBZFS_E_REPLICATION_BAD_RESUME_TOKEN),
        R::RedactedResume => About::new(RLIBZFS_E_REPLICATION_REDACTED_RESUME),
        R::ResumeSnapshotGone(snapshot) => named(RLIBZFS_E_REPLICATION_RESUME_SNAPSHOT_GONE, snapshot),
        R::ResumeSnapshotChanged(snapshot) => named(RLIBZFS_E_REPLICATION_RESUME_SNAPSHOT_CHANGED, snapshot),
        R::ResumeSourceGone(_) => About::new(RLIBZFS_E_REPLICATION_RESUME_SOURCE_GONE),
    }
}

/// Whether the call did what it was asked before the error.
fn change_applied(error: &Error) -> bool {
    matches!(
        error,
        Error::HistoryNotLogged { .. }
            | Error::NotMounted { .. }
            | Error::MountFlags { .. }
            | Error::Replication {
                reason: ReplicationError::Untidy(_),
                ..
            }
    )
}

const EPROTO: c_int = 71;

/// The number that the call sets `errno` to: that of the error itself, else that of what caused it, else one for the
/// kind of error.
fn errnum(error: &Error) -> c_int {
    use truenas_zfs_ioctl::Error as Ioctl;
    if let Some(errno) = error.errno() {
        return errno.0;
    }
    if let Error::NotMounted { source, .. } = error {
        return errnum(source);
    }
    let of_its_kind = match error {
        Error::SecretMemory(errno) | Error::Ioctl(Ioctl::SecretMemory(errno)) => errno.0,
        Error::PropertyRefused { .. }
        | Error::KeyRefused { .. }
        | Error::ResourceRefused { .. }
        | Error::PoolRefused { .. }
        | Error::DeviceRefused { .. }
        | Error::Import { .. }
        | Error::Ioctl(Ioctl::BadName(_) | Ioctl::Encode { .. }) => Errno::EINVAL.0,
        Error::Ioctl(Ioctl::UnsupportedModule(_) | Ioctl::UnsupportedKernel(_)) => Errno::ENOTSUP.0,
        Error::BadReply { .. } | Error::Ioctl(Ioctl::BadReply { .. } | Ioctl::Decode { .. } | Ioctl::BadVersion(_)) => {
            EPROTO
        }
        _ => Errno::EIO.0,
    };
    let caused = causes(error).find_map(|cause| {
        let system = cause.downcast_ref::<io::Error>().and_then(io::Error::raw_os_error);
        system.or_else(|| cause.downcast_ref::<Ioctl>()?.errno().map(|errno| errno.0))
    });
    caused.unwrap_or(of_its_kind)
}

/// The error's text and that of each cause, unless the text before it has said it already.
fn sentence(error: &dyn std::error::Error) -> String {
    causes(error).fold(error.to_string(), |text, cause| {
        let more = cause.to_string();
        match text.ends_with(&more) {
            true => text,
            false => format!("{text}: {more}"),
        }
    })
}

fn causes<'a>(error: &'a dyn std::error::Error) -> impl Iterator<Item = &'a (dyn std::error::Error + 'static)> {
    iter::successors(error.source(), |&cause| cause.source())
}

/// The form in C of an error, whose strings and arrays go to `arena`.
pub(crate) fn describe(fail: &Fail, arena: &mut Arena) -> rlibzfs_error {
    let (errnum, change_applied, text, about) = match fail {
        Fail::Library(error) => return error.give(arena),
        Fail::System(error) => {
            let errno = error.raw_os_error().unwrap_or(Errno::EIO.0);
            (
                errno,
                false,
                sentence(error),
                About::new(rlibzfs_code::RLIBZFS_E_CALL_SYSTEM),
            )
        }
        Fail::Argument { name, why } => {
            let about = About::new(rlibzfs_code::RLIBZFS_E_CALL_ARGUMENT).of(name);
            (Errno::EINVAL.0, false, format!("argument {name} {why}"), about)
        }
        Fail::Bug(message) => {
            let text = format!("the library has a bug: {message}");
            (Errno::EIO.0, false, text, About::new(rlibzfs_code::RLIBZFS_E_CALL_BUG))
        }
    };
    put_together(errnum, change_applied, &text, &about, arena)
}

impl Give for Error {
    type C = rlibzfs_error;

    fn give(&self, arena: &mut Arena) -> rlibzfs_error {
        put_together(
            errnum(self),
            change_applied(self),
            &sentence(self),
            &library(self),
            arena,
        )
    }
}

fn put_together(
    errnum: c_int,
    change_applied: bool,
    text: &str,
    about: &About<'_>,
    arena: &mut Arena,
) -> rlibzfs_error {
    let (failures, num_failures) = array(&about.items, arena);
    rlibzfs_error {
        errnum,
        area: about.code.area(),
        code: about.code,
        change_applied,
        text: text.give(arena),
        subject: about.subject.give(arena),
        failures,
        num_failures,
    }
}

#[cfg(test)]
mod tests;
