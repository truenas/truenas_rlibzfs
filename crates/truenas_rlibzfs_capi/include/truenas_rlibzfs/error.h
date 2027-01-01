/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_ERROR_H
#define TRUENAS_RLIBZFS_ERROR_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"

// What an error is about. A code starts with the name and number of its area, so that `RLIBZFS_E_KEY_LOADED`, which is
// 503, is in `RLIBZFS_AREA_KEY`, which is 5.
enum rlibzfs_area {
    // No call of the thread has failed yet.
    RLIBZFS_AREA_NONE = 0,
    // The call itself: an argument, a system call that it made or a bug in the library.
    RLIBZFS_AREA_CALL = 1,
    // The ZFS module, which is missing, not supported or not readable.
    RLIBZFS_AREA_MODULE = 2,
    // A request to the kernel, or its answer.
    RLIBZFS_AREA_KERNEL = 3,
    // A property or its value.
    RLIBZFS_AREA_PROPERTY = 4,
    // An encryption key.
    RLIBZFS_AREA_KEY = 5,
    // A filesystem, volume, snapshot or hold.
    RLIBZFS_AREA_RESOURCE = 6,
    // Mounting and unmounting.
    RLIBZFS_AREA_MOUNT = 7,
    // A pool.
    RLIBZFS_AREA_POOL = 8,
    // A device or another vdev of a pool.
    RLIBZFS_AREA_DEVICE = 9,
    // Searching for pools and importing them.
    RLIBZFS_AREA_IMPORT = 10,
    // Sending and receiving.
    RLIBZFS_AREA_REPLICATION = 11,
};

// Why a call failed. A code keeps its number, and a new reason gets a new one.
enum rlibzfs_code {
    // No call of the thread has failed yet.
    RLIBZFS_E_NONE = 0,
    // An argument is missing, is not UTF-8 or has a value that its type does not list. `subject` names it.
    RLIBZFS_E_CALL_ARGUMENT = 100,
    // A system call failed.
    RLIBZFS_E_CALL_SYSTEM = 101,
    // The library has a bug, which stopped the call.
    RLIBZFS_E_CALL_BUG = 102,
    // The version of the ZFS module cannot be read, which usually means that it is not loaded.
    RLIBZFS_E_MODULE_NOT_FOUND = 200,
    // The version of the ZFS module does not parse.
    RLIBZFS_E_MODULE_BAD_VERSION = 201,
    // The loaded module is of a ZFS release that the library does not support.
    RLIBZFS_E_MODULE_UNSUPPORTED = 202,
    // The kernel is older than Linux 6.18.
    RLIBZFS_E_MODULE_UNSUPPORTED_KERNEL = 203,
    // The ZFS device cannot be opened.
    RLIBZFS_E_MODULE_OPEN = 204,
    // A sysfs file of the module cannot be read, or holds something unexpected.
    RLIBZFS_E_MODULE_SYSFS = 205,
    // The kernel failed the call, and `errnum` says why.
    RLIBZFS_E_KERNEL_FAILED = 300,
    // The kernel failed some of the call's items, which `failures` lists.
    RLIBZFS_E_KERNEL_ITEMS_FAILED = 301,
    // A channel program failed.
    RLIBZFS_E_KERNEL_PROGRAM_FAILED = 302,
    // The module does not have the ioctl that the call needs.
    RLIBZFS_E_KERNEL_UNSUPPORTED_IOCTL = 303,
    // The module refused the arguments of an ioctl.
    RLIBZFS_E_KERNEL_BAD_IOCTL_ARGS = 304,
    // The kernel returned something that the library cannot read.
    RLIBZFS_E_KERNEL_BAD_REPLY = 305,
    // A name or other text is too long for the kernel.
    RLIBZFS_E_KERNEL_BAD_TEXT = 306,
    // The arguments of an ioctl cannot be packed.
    RLIBZFS_E_KERNEL_ENCODE = 307,
    // No property has the name.
    RLIBZFS_E_PROPERTY_UNKNOWN = 400,
    // The property cannot be set.
    RLIBZFS_E_PROPERTY_READONLY = 401,
    // The property can be set only when its resource or pool is created.
    RLIBZFS_E_PROPERTY_CREATION_ONLY = 402,
    // The property is not inherited.
    RLIBZFS_E_PROPERTY_NOT_INHERITED = 403,
    // The property can be set only when the pool is imported.
    RLIBZFS_E_PROPERTY_IMPORT_ONLY = 404,
    // The property does not apply to the type of the resource.
    RLIBZFS_E_PROPERTY_NOT_FOR_TYPE = 405,
    // The property takes a number.
    RLIBZFS_E_PROPERTY_NEEDS_NUMBER = 406,
    // The property takes text.
    RLIBZFS_E_PROPERTY_NEEDS_TEXT = 407,
    // The property has no value of the name or number.
    RLIBZFS_E_PROPERTY_NO_SUCH_VALUE = 408,
    // The text is too long for a property.
    RLIBZFS_E_PROPERTY_TOO_LONG = 409,
    // The value breaks a rule of the property.
    RLIBZFS_E_PROPERTY_BAD_VALUE = 410,
    // The block size is larger than the pool's largest block.
    RLIBZFS_E_PROPERTY_BLOCK_TOO_LARGE = 411,
    // Another field of the arguments gives the property.
    RLIBZFS_E_PROPERTY_GIVEN_BY_ARGS = 412,
    // The property comes with the stream that is received.
    RLIBZFS_E_PROPERTY_FROM_STREAM = 413,
    // The encryption property cannot be set or excluded for a raw stream.
    RLIBZFS_E_PROPERTY_NOT_FOR_RAW = 414,
    // The encryption property can only be excluded for an incremental stream.
    RLIBZFS_E_PROPERTY_NOT_FOR_INCREMENTAL = 415,
    // The name of the user property is too long for the kernel to mark it inherited.
    RLIBZFS_E_PROPERTY_TOO_LONG_TO_INHERIT = 416,
    // The resource is not encrypted.
    RLIBZFS_E_KEY_NOT_ENCRYPTED = 500,
    // The resource is not an encryption root. `failures` names the one whose key it uses.
    RLIBZFS_E_KEY_NOT_ENCRYPTION_ROOT = 501,
    // The `keylocation` is `prompt`, and the call gives no key.
    RLIBZFS_E_KEY_NOT_GIVEN = 502,
    // The key is loaded already.
    RLIBZFS_E_KEY_LOADED = 503,
    // The location of the key is not a `file:///` URI.
    RLIBZFS_E_KEY_UNSUPPORTED_LOCATION = 504,
    // The raw key is not 32 bytes long.
    RLIBZFS_E_KEY_RAW_LENGTH = 505,
    // The hex key is not 64 hex digits.
    RLIBZFS_E_KEY_BAD_HEX = 506,
    // The new passphrase is not 8 to 512 bytes long.
    RLIBZFS_E_KEY_PASSPHRASE_LENGTH = 507,
    // The passphrase holds a NUL byte.
    RLIBZFS_E_KEY_NUL_IN_PASSPHRASE = 508,
    // The new passphrase has too few PBKDF2 iterations.
    RLIBZFS_E_KEY_TOO_FEW_ITERATIONS = 509,
    // The new passphrase has too many PBKDF2 iterations.
    RLIBZFS_E_KEY_TOO_MANY_ITERATIONS = 510,
    // The stored number of PBKDF2 iterations makes no key.
    RLIBZFS_E_KEY_UNUSABLE_ITERATIONS = 511,
    // The root dataset of a pool has no parent to inherit a key from.
    RLIBZFS_E_KEY_ROOT_DATASET = 512,
    // The key of the resource is not loaded.
    RLIBZFS_E_KEY_NOT_LOADED = 513,
    // A key file cannot be read.
    RLIBZFS_E_KEY_FILE = 514,
    // There is no `memfd_secret` memory for a key, which is never put in other memory.
    RLIBZFS_E_KEY_SECRET_MEMORY = 515,
    // OpenSSL failed.
    RLIBZFS_E_KEY_CRYPTO = 516,
    // The resource cannot have the name. `text` says which rule it breaks.
    RLIBZFS_E_RESOURCE_BAD_NAME = 600,
    // A filesystem or volume has the name already.
    RLIBZFS_E_RESOURCE_EXISTS = 601,
    // The name is a pool's, whose root dataset comes and goes with the pool.
    RLIBZFS_E_RESOURCE_IS_POOL = 602,
    // The parent does not exist.
    RLIBZFS_E_RESOURCE_NO_PARENT = 603,
    // The parent is not a filesystem.
    RLIBZFS_E_RESOURCE_PARENT_NOT_FILESYSTEM = 604,
    // The name is not in the same pool as another one of the call.
    RLIBZFS_E_RESOURCE_OTHER_POOL = 605,
    // The call names two snapshots of one filesystem or volume.
    RLIBZFS_E_RESOURCE_SAME_RESOURCE = 606,
    // The snapshot's new name is of another filesystem or volume.
    RLIBZFS_E_RESOURCE_OTHER_RESOURCE = 607,
    // The tag of a hold is 256 bytes or longer.
    RLIBZFS_E_RESOURCE_TAG_TOO_LONG = 608,
    // The snapshot has no hold with the tag.
    RLIBZFS_E_RESOURCE_NO_SUCH_HOLD = 609,
    // The resource has the children or snapshots in `failures`, which only a recursive destroy destroys.
    RLIBZFS_E_RESOURCE_HAS_DEPENDENTS = 610,
    // The snapshots have the clones in `failures`, which only a destroy of clones destroys.
    RLIBZFS_E_RESOURCE_HAS_CLONES = 611,
    // The new name is the one that the resource has.
    RLIBZFS_E_RESOURCE_SAME_NAME = 612,
    // The new name is beneath the resource itself.
    RLIBZFS_E_RESOURCE_BENEATH_ITSELF = 613,
    // The filesystem or volume is being received and has no type yet.
    RLIBZFS_E_RESOURCE_BEING_RECEIVED = 614,
    // A destroy left the resources in `failures`.
    RLIBZFS_E_RESOURCE_NOT_DESTROYED = 615,
    // A snapshot of the clone to promote has the name of one of its origin's. `failures` names it.
    RLIBZFS_E_RESOURCE_PROMOTE_CONFLICT = 616,
    // What the call would destroy is mounted at the mount points in `failures`, and the call does not unmount it.
    RLIBZFS_E_RESOURCE_MOUNTED = 617,
    // The filesystem has `canmount=off`, and the mount is not forced.
    RLIBZFS_E_MOUNT_CANMOUNT_OFF = 700,
    // The resource is redacted, and the mount is not forced.
    RLIBZFS_E_MOUNT_REDACTED = 701,
    // The resource has no `mountpoint` of its own, and the call gives none.
    RLIBZFS_E_MOUNT_NO_MOUNTPOINT = 702,
    // The mount point is not an absolute path, or is `/`.
    RLIBZFS_E_MOUNT_BAD_MOUNT_POINT = 703,
    // The directory to mount on is not empty, and `overlay` is off.
    RLIBZFS_E_MOUNT_NOT_EMPTY = 704,
    // The resource is not mounted at the mount point.
    RLIBZFS_E_MOUNT_NOT_MOUNTED_AT = 705,
    // A filesystem or snapshot could not be mounted.
    RLIBZFS_E_MOUNT_FAILED = 707,
    // A filesystem or snapshot could not be unmounted.
    RLIBZFS_E_MOUNT_UNMOUNT_FAILED = 708,
    // The change was made, but a filesystem that it mounts could not be mounted.
    RLIBZFS_E_MOUNT_NOT_MOUNTED = 709,
    // The properties were set, but the flags of a mount could not be brought in line with them.
    RLIBZFS_E_MOUNT_FLAGS = 710,
    // The mount table cannot be read.
    RLIBZFS_E_MOUNT_TABLE = 711,
    // The pool cannot have the name. `text` says which rule it breaks.
    RLIBZFS_E_POOL_BAD_NAME = 800,
    // No imported pool has the name.
    RLIBZFS_E_POOL_NOT_FOUND = 801,
    // The pool is given no storage vdev.
    RLIBZFS_E_POOL_NO_STORAGE = 802,
    // The pool is given no vdev to add.
    RLIBZFS_E_POOL_NOTHING_TO_ADD = 803,
    // The amount to prune from the dedup table is out of range.
    RLIBZFS_E_POOL_PRUNE_AMOUNT = 804,
    // The pool has `compatibility=legacy`, so it is not upgraded.
    RLIBZFS_E_POOL_LEGACY_COMPATIBILITY = 805,
    // No device of the pool supports trimming.
    RLIBZFS_E_POOL_NO_TRIM_SUPPORT = 806,
    // No device of the pool has a trim to stop.
    RLIBZFS_E_POOL_NOT_TRIMMING = 807,
    // A new vdev is refused. `text` says which one and why.
    RLIBZFS_E_POOL_VDEV = 808,
    // The change was made, but its line could not be logged to the pool's history.
    RLIBZFS_E_POOL_HISTORY_NOT_LOGGED = 809,
    // A scrub of the pool runs.
    RLIBZFS_E_POOL_SCRUBBING = 810,
    // A scrub of the pool is paused.
    RLIBZFS_E_POOL_SCRUB_PAUSED = 811,
    // An error scrub of the pool runs.
    RLIBZFS_E_POOL_ERROR_SCRUBBING = 812,
    // An error scrub of the pool is paused.
    RLIBZFS_E_POOL_ERROR_SCRUB_PAUSED = 813,
    // A resilver of the pool runs.
    RLIBZFS_E_POOL_RESILVERING = 814,
    // A sequential rebuild of the pool runs.
    RLIBZFS_E_POOL_REBUILDING = 815,
    // The pool has no scrub to stop.
    RLIBZFS_E_POOL_NOT_SCRUBBING = 816,
    // The pool does not have the feature enabled that the one of `failures` names.
    RLIBZFS_E_POOL_NEEDS_FEATURE = 817,
    // Resources of the pool are mounted at the mount points in `failures`, and the call does not unmount them.
    RLIBZFS_E_POOL_MOUNTED = 818,
    // No vdev of the pool has the name.
    RLIBZFS_E_DEVICE_NOT_FOUND = 900,
    // The device is a hot spare that is not in use.
    RLIBZFS_E_DEVICE_HOT_SPARE = 901,
    // The device is a cache device.
    RLIBZFS_E_DEVICE_CACHE = 902,
    // The device is a cache device, which cannot grow.
    RLIBZFS_E_DEVICE_CACHE_EXPAND = 903,
    // The device is in a vdev that is full.
    RLIBZFS_E_DEVICE_TOO_WIDE = 904,
    // The device cannot replace itself, since it has no path in UTF-8.
    RLIBZFS_E_DEVICE_NOT_REPLACEABLE_BY_ITSELF = 905,
    // The pool's version is too old to remove the log device.
    RLIBZFS_E_DEVICE_POOL_VERSION = 906,
    // The path of the new device holds a NUL byte.
    RLIBZFS_E_DEVICE_NUL_IN_PATH = 907,
    // The labels of a device cannot be read or cleared.
    RLIBZFS_E_DEVICE_LABEL = 908,
    // A search for pools cannot read a path.
    RLIBZFS_E_IMPORT_SEARCH = 1000,
    // The pool has an on-disk version that ZFS does not know.
    RLIBZFS_E_IMPORT_UNSUPPORTED_VERSION = 1001,
    // The pool uses the features in `failures`, which the module does not have.
    RLIBZFS_E_IMPORT_UNSUPPORTED_FEATURES = 1002,
    // Another host had the pool imported last and did not export it. A forced import takes it.
    RLIBZFS_E_IMPORT_OTHER_HOST = 1003,
    // Another host has the pool imported.
    RLIBZFS_E_IMPORT_ACTIVE_ON_HOST = 1004,
    // The pool has `multihost` on, and this host has no host id.
    RLIBZFS_E_IMPORT_NO_HOSTID = 1005,
    // The multihost claim could not be written to a device that should be present.
    RLIBZFS_E_IMPORT_CLAIM_DEVICE_MISSING = 1006,
    // The multihost claim could not be written to a device.
    RLIBZFS_E_IMPORT_CLAIM_WRITE_FAILED = 1007,
    // The log devices in `failures` are missing.
    RLIBZFS_E_IMPORT_MISSING_LOG = 1008,
    // A pool has the name, or the pool is imported already.
    RLIBZFS_E_IMPORT_EXISTS = 1009,
    // A device of the pool is read-only.
    RLIBZFS_E_IMPORT_READ_ONLY_DEVICE = 1010,
    // A device of the pool is in use.
    RLIBZFS_E_IMPORT_DEVICE_IN_USE = 1011,
    // With the pool's new name, a resource's name would be too long.
    RLIBZFS_E_IMPORT_NAME_TOO_LONG = 1012,
    // The kernel cannot use the pool's configuration.
    RLIBZFS_E_IMPORT_BAD_CONFIG = 1013,
    // The kernel failed the import, and `errnum` says why.
    RLIBZFS_E_IMPORT_FAILED = 1014,
    // The stream could not be read or written.
    RLIBZFS_E_REPLICATION_IO = 1100,
    // The stream cannot be received. `text` says why.
    RLIBZFS_E_REPLICATION_BAD_STREAM = 1101,
    // The incremental source is not an earlier snapshot of the same filesystem or volume, or of its origin.
    RLIBZFS_E_REPLICATION_NOT_EARLIER = 1102,
    // The incremental source does not exist.
    RLIBZFS_E_REPLICATION_NO_INCREMENTAL_SOURCE = 1103,
    // A filesystem or volume beneath the one sent lacks the snapshot.
    RLIBZFS_E_REPLICATION_MISSING_SNAPSHOT = 1104,
    // An encrypted filesystem or volume can be sent with its properties only raw.
    RLIBZFS_E_REPLICATION_NEEDS_RAW = 1105,
    // The key is not loaded.
    RLIBZFS_E_REPLICATION_KEY_NOT_LOADED = 1106,
    // The snapshot has large microzaps, which need a stream with large blocks.
    RLIBZFS_E_REPLICATION_NEEDS_LARGE_BLOCKS = 1107,
    // The stream would have more snapshots and properties than a receive reads.
    RLIBZFS_E_REPLICATION_HEADER_TOO_LARGE = 1108,
    // A signal interrupted the call.
    RLIBZFS_E_REPLICATION_INTERRUPTED = 1109,
    // The replication was cancelled.
    RLIBZFS_E_REPLICATION_CANCELLED = 1110,
    // A send of intermediate snapshots names no incremental source.
    RLIBZFS_E_REPLICATION_INTERMEDIATES_NEED_FROM = 1111,
    // The resources in `failures` each wait for another of them to be sent.
    RLIBZFS_E_REPLICATION_DEPENDENCY_CYCLE = 1112,
    // More than one snapshot cannot be sent from a bookmark.
    RLIBZFS_E_REPLICATION_BOOKMARK_WITH_MANY = 1113,
    // The incremental source of a send of more than one snapshot is of another filesystem or volume.
    RLIBZFS_E_REPLICATION_NOT_SAME_FILESYSTEM = 1114,
    // A stream of more than one snapshot cannot be received into a snapshot's name.
    RLIBZFS_E_REPLICATION_SNAPSHOT_FOR_MANY = 1115,
    // A stream of more than one snapshot, or with properties, cannot be received as a clone of an origin.
    RLIBZFS_E_REPLICATION_ORIGIN_FOR_COMPOUND = 1116,
    // The origin does not exist.
    RLIBZFS_E_REPLICATION_NO_ORIGIN = 1117,
    // The origin of a clone in the stream does not exist here.
    RLIBZFS_E_REPLICATION_NO_CLONE_ORIGIN = 1118,
    // The target exists, and only a forced receive replaces it.
    RLIBZFS_E_REPLICATION_NEEDS_FORCE = 1119,
    // The target has snapshots, which must be destroyed before it is replaced.
    RLIBZFS_E_REPLICATION_HAS_SNAPSHOTS = 1120,
    // A volume cannot replace the root dataset of a pool.
    RLIBZFS_E_REPLICATION_VOLUME_OVER_ROOT = 1121,
    // A volume cannot replace a filesystem that has children.
    RLIBZFS_E_REPLICATION_VOLUME_OVER_CHILDREN = 1122,
    // The target existed before the receive to resume, which only a forced receive resumes.
    RLIBZFS_E_REPLICATION_RESUME_EXISTS = 1123,
    // The target is a clone, which must be destroyed before it is replaced.
    RLIBZFS_E_REPLICATION_IS_CLONE = 1124,
    // A raw stream cannot add to a target that is not encrypted.
    RLIBZFS_E_REPLICATION_RAW_OVER_UNENCRYPTED = 1125,
    // A forced receive replaces no encrypted target, and none with an encrypted stream.
    RLIBZFS_E_REPLICATION_FORCE_OVER_ENCRYPTED = 1126,
    // The target does not exist, and the stream adds to it.
    RLIBZFS_E_REPLICATION_NO_DESTINATION = 1127,
    // The parent of the target does not exist.
    RLIBZFS_E_REPLICATION_NO_PARENT = 1128,
    // The parent of the target is not a filesystem.
    RLIBZFS_E_REPLICATION_PARENT_NOT_FILESYSTEM = 1129,
    // The target's most recent snapshot is not the stream's incremental source.
    RLIBZFS_E_REPLICATION_SOURCE_MISMATCH = 1130,
    // The target changed since its most recent snapshot, which only a forced receive undoes.
    RLIBZFS_E_REPLICATION_MODIFIED = 1131,
    // The snapshot to receive exists, or the name of the target is taken.
    RLIBZFS_E_REPLICATION_EXISTS = 1132,
    // The encryption key of a raw stream could not be made for the target.
    RLIBZFS_E_REPLICATION_NEW_KEY_FAILED = 1133,
    // The encryption key of a raw stream is not the target's.
    RLIBZFS_E_REPLICATION_KEY_MISMATCH = 1134,
    // A stream with embedded data cannot be received into an encrypted target.
    RLIBZFS_E_REPLICATION_EMBEDDED_INTO_ENCRYPTED = 1135,
    // The stream ended early. A resumable receive kept what came, and the target's `receive_resume_token` resumes it.
    RLIBZFS_E_REPLICATION_TRUNCATED = 1136,
    // The stream failed its checksum. A resumable receive kept what came, and the target's `receive_resume_token`
    // resumes it.
    RLIBZFS_E_REPLICATION_CHECKSUM = 1137,
    // The stream lacks the large blocks that the target was received with.
    RLIBZFS_E_REPLICATION_LARGE_BLOCK_MISMATCH = 1138,
    // The pool must be upgraded to receive the stream.
    RLIBZFS_E_REPLICATION_POOL_NEEDS_UPGRADE = 1139,
    // The pool does not support the encryption of the raw stream.
    RLIBZFS_E_REPLICATION_CRYPTO_NOT_SUPPORTED = 1140,
    // The target's quota is exceeded.
    RLIBZFS_E_REPLICATION_QUOTA_EXCEEDED = 1141,
    // The source snapshot of a raw incremental stream has no IV set GUID.
    RLIBZFS_E_REPLICATION_IVSET_GUID_MISSING = 1142,
    // The source snapshot of a raw incremental stream has another IV set GUID than the target's.
    RLIBZFS_E_REPLICATION_IVSET_GUID_MISMATCH = 1143,
    // The raw stream lacks the flag of spill blocks.
    RLIBZFS_E_REPLICATION_SPILL_BLOCK_FLAG_MISSING = 1144,
    // The target holds a receive to resume or abort first.
    RLIBZFS_E_REPLICATION_PARTIALLY_COMPLETE = 1145,
    // The streams were received, but the resources in `failures` could not be destroyed, renamed or promoted to match.
    RLIBZFS_E_REPLICATION_UNTIDY = 1146,
    // The target holds no receive to abort.
    RLIBZFS_E_REPLICATION_NO_RESUMABLE_STATE = 1147,
    // The resume token cannot be decoded. `text` says why.
    RLIBZFS_E_REPLICATION_BAD_RESUME_TOKEN = 1148,
    // The resume token is of a redacted stream.
    RLIBZFS_E_REPLICATION_REDACTED_RESUME = 1149,
    // The snapshot that the resume token is of is gone.
    RLIBZFS_E_REPLICATION_RESUME_SNAPSHOT_GONE = 1150,
    // The snapshot that the resume token is of is another one now.
    RLIBZFS_E_REPLICATION_RESUME_SNAPSHOT_CHANGED = 1151,
    // The incremental source of the resume token is gone.
    RLIBZFS_E_REPLICATION_RESUME_SOURCE_GONE = 1152,
};

// What failed, or stands in the way of the call.
struct rlibzfs_failure {
    // The name of the resource, property, feature, device or host, or the mount point.
    const char *name;
    // Why it failed, or 0 when the error's code says so.
    int errnum;
    // What a destroy left, or 0 for anything else.
    enum rlibzfs_type kind;
    // Whether a destroy left it for a reason of its own, rather than for another item of the list.
    bool root_cause;
    // The tags of the holds that kept a snapshot from being destroyed.
    const char *const *holds;
    // How many tags `holds` has.
    size_t num_holds;
    // The clones that kept a snapshot from being destroyed.
    const char *const *clones;
    // How many names `clones` has.
    size_t num_clones;
    // What a feature that the module lacks does, or NULL.
    const char *description;
};

// What went wrong in a call.
struct rlibzfs_error {
    // What the call set `errno` to: a number of `errno.h`, or from 1024 up, one of ZFS's own (`zfs_errno_t`).
    int errnum;
    // What the error is about.
    enum rlibzfs_area area;
    // The reason.
    enum rlibzfs_code code;
    // Whether the change that the call asks for was made, and only a later step failed.
    bool change_applied;
    // The error as an English sentence, for a log.
    const char *text;
    // The pool, resource, property, device, file or argument that the error is about, or NULL.
    const char *subject;
    // Each item that failed or stands in the way.
    const struct rlibzfs_failure *failures;
    // How many items `failures` has.
    size_t num_failures;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// What went wrong in the calling thread's last call that failed, which its next one that fails replaces. It is never
// NULL. Before any call has failed, its code is `RLIBZFS_E_NONE`.
const struct rlibzfs_error *rlibzfs_last_error(void);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_ERROR_H */
