/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_VDEV_H
#define TRUENAS_RLIBZFS_VDEV_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"
#include "props.h"

// The health of a pool or vdev, as `zpool list` and `zpool status` show it.
enum rlibzfs_health {
    // Not read.
    RLIBZFS_HEALTH_NONE = 0,
    // Every vdev works.
    RLIBZFS_HEALTH_ONLINE = 1,
    // It works with reduced redundancy.
    RLIBZFS_HEALTH_DEGRADED = 2,
    // It cannot be used.
    RLIBZFS_HEALTH_FAULTED = 3,
    // It is offline.
    RLIBZFS_HEALTH_OFFLINE = 4,
    // It cannot be opened.
    RLIBZFS_HEALTH_UNAVAIL = 5,
    // The device was removed.
    RLIBZFS_HEALTH_REMOVED = 6,
    // It was split off into another pool.
    RLIBZFS_HEALTH_SPLIT = 7,
    // I/O to the pool is suspended.
    RLIBZFS_HEALTH_SUSPENDED = 8,
    // It is in a state without a name.
    RLIBZFS_HEALTH_UNKNOWN = 9,
};

// The state of a vdev.
enum rlibzfs_vdev_state {
    // Not opened yet.
    RLIBZFS_VDEV_STATE_UNKNOWN = 0,
    // Closed.
    RLIBZFS_VDEV_STATE_CLOSED = 1,
    // Taken offline by an administrator.
    RLIBZFS_VDEV_STATE_OFFLINE = 2,
    // Removed from the system.
    RLIBZFS_VDEV_STATE_REMOVED = 3,
    // Could not be opened, for the reason in `aux`.
    RLIBZFS_VDEV_STATE_CANT_OPEN = 4,
    // Faulted by too many errors or by an administrator.
    RLIBZFS_VDEV_STATE_FAULTED = 5,
    // Works, but its redundancy is reduced.
    RLIBZFS_VDEV_STATE_DEGRADED = 6,
    // Works.
    RLIBZFS_VDEV_STATE_HEALTHY = 7,
};

// A class of a pool's top-level vdevs, hot spares and cache devices, as `zpool status` groups them.
enum rlibzfs_vdev_class {
    // None, as for a vdev beneath another, and for what a removed log device or vdev left.
    RLIBZFS_VDEV_CLASS_NONE = 0,
    // It holds the pool's data.
    RLIBZFS_VDEV_CLASS_STORAGE = 1,
    // It holds the intent log.
    RLIBZFS_VDEV_CLASS_LOG = 2,
    // It holds metadata and small blocks.
    RLIBZFS_VDEV_CLASS_SPECIAL = 3,
    // It holds the dedup tables.
    RLIBZFS_VDEV_CLASS_DEDUP = 4,
    // A cache device.
    RLIBZFS_VDEV_CLASS_CACHE = 5,
    // A hot spare.
    RLIBZFS_VDEV_CLASS_SPARE = 6,
};

// The state of a pool in its configuration or in the label of a device.
enum rlibzfs_pool_state {
    // Imported.
    RLIBZFS_POOL_STATE_ACTIVE = 0,
    // Exported.
    RLIBZFS_POOL_STATE_EXPORTED = 1,
    // Destroyed.
    RLIBZFS_POOL_STATE_DESTROYED = 2,
    // The label of a hot spare.
    RLIBZFS_POOL_STATE_SPARE = 3,
    // The label of a cache device.
    RLIBZFS_POOL_STATE_L2CACHE = 4,
    // Being created.
    RLIBZFS_POOL_STATE_UNINITIALIZED = 5,
    // Could not be opened.
    RLIBZFS_POOL_STATE_UNAVAIL = 6,
    // Another host may have it imported.
    RLIBZFS_POOL_STATE_POTENTIALLY_ACTIVE = 7,
};

// Why a vdev is in its state.
enum rlibzfs_vdev_aux {
    // No reason.
    RLIBZFS_VDEV_AUX_NONE = 0,
    // The device could not be opened.
    RLIBZFS_VDEV_AUX_OPEN_FAILED = 1,
    // The data on it is corrupt.
    RLIBZFS_VDEV_AUX_CORRUPT_DATA = 2,
    // Too few of its children work.
    RLIBZFS_VDEV_AUX_NO_REPLICAS = 3,
    // The sum of the vdevs' GUIDs does not match the label.
    RLIBZFS_VDEV_AUX_BAD_GUID_SUM = 4,
    // The device is too small.
    RLIBZFS_VDEV_AUX_TOO_SMALL = 5,
    // The label is bad.
    RLIBZFS_VDEV_AUX_BAD_LABEL = 6,
    // Its version on disk is newer than the module's.
    RLIBZFS_VDEV_AUX_VERSION_NEWER = 7,
    // Its version on disk is older than the module supports.
    RLIBZFS_VDEV_AUX_VERSION_OLDER = 8,
    // The pool uses features that the module does not support.
    RLIBZFS_VDEV_AUX_UNSUP_FEAT = 9,
    // A hot spare took its place.
    RLIBZFS_VDEV_AUX_SPARED = 10,
    // It had too many errors.
    RLIBZFS_VDEV_AUX_ERR_EXCEEDED = 11,
    // I/O failed.
    RLIBZFS_VDEV_AUX_IO_FAILURE = 12,
    // The intent log could not be read.
    RLIBZFS_VDEV_AUX_BAD_LOG = 13,
    // Faulted from outside ZFS.
    RLIBZFS_VDEV_AUX_EXTERNAL = 14,
    // Split off into another pool.
    RLIBZFS_VDEV_AUX_SPLIT_POOL = 15,
    // Its ashift is not valid.
    RLIBZFS_VDEV_AUX_BAD_ASHIFT = 16,
    // Faulted from outside ZFS, across imports.
    RLIBZFS_VDEV_AUX_EXTERNAL_PERSIST = 17,
    // The pool is active on another host.
    RLIBZFS_VDEV_AUX_ACTIVE = 18,
    // All of its children are offline.
    RLIBZFS_VDEV_AUX_CHILDREN_OFFLINE = 19,
    // Its ashift is larger than the pool allows.
    RLIBZFS_VDEV_AUX_ASHIFT_TOO_BIG = 20,
};

// How far initializing or trimming a vdev got.
enum rlibzfs_action_state {
    // It never ran.
    RLIBZFS_ACTION_STATE_NONE = 0,
    // It is running.
    RLIBZFS_ACTION_STATE_ACTIVE = 1,
    // It was canceled.
    RLIBZFS_ACTION_STATE_CANCELED = 2,
    // It is suspended.
    RLIBZFS_ACTION_STATE_SUSPENDED = 3,
    // It finished.
    RLIBZFS_ACTION_STATE_COMPLETE = 4,
};

// How far a sequential rebuild got.
enum rlibzfs_rebuild_state {
    // It never ran.
    RLIBZFS_REBUILD_STATE_NONE = 0,
    // It is running.
    RLIBZFS_REBUILD_STATE_ACTIVE = 1,
    // It was canceled.
    RLIBZFS_REBUILD_STATE_CANCELED = 2,
    // It finished.
    RLIBZFS_REBUILD_STATE_COMPLETE = 3,
};

// What `rlibzfs_vdev_properties()` reads.
struct rlibzfs_vdev_properties_args {
    // The pool. It has to be given.
    const char *pool;
    // The GUID of the vdev, which can be the pool's root or any beneath it.
    uint64_t guid;
};

// The statistics of a vdev. The bytes are those of the vdev's own space.
struct rlibzfs_vdev_stats {
    // Nanoseconds since the vdev was loaded.
    uint64_t timestamp;
    // The state.
    enum rlibzfs_vdev_state state;
    // Why it is in its state.
    enum rlibzfs_vdev_aux aux;
    // The state and its reason as `zpool status` shows them in one word.
    enum rlibzfs_health health;
    // Bytes allocated.
    uint64_t alloc;
    // Bytes that it holds.
    uint64_t space;
    // Bytes that it holds, less what RAID-Z needs for itself.
    uint64_t dspace;
    // The size of a device that could replace it.
    uint64_t rsize;
    // Bytes that it could grow by.
    uint64_t esize;
    // How many I/Os it did: none, reads, writes, frees, claims, and flushes and trims together.
    uint64_t ops[6];
    // How many bytes they moved, in the same order.
    uint64_t bytes[6];
    // Read errors.
    uint64_t read_errors;
    // Write errors.
    uint64_t write_errors;
    // Checksum errors.
    uint64_t checksum_errors;
    // Errors while initializing.
    uint64_t initialize_errors;
    // Bytes repaired.
    uint64_t self_healed;
    // Whether it is being removed.
    bool scan_removing;
    // Bytes that the current scan processed on it.
    uint64_t scan_processed;
    // Its fragmentation in percent, or `RLIBZFS_NONE` when it cannot be known.
    uint64_t fragmentation;
    // Bytes initialized.
    uint64_t initialize_bytes_done;
    // Bytes to initialize.
    uint64_t initialize_bytes_est;
    // How far initializing got.
    enum rlibzfs_action_state initialize_state;
    // When initializing last changed its state, in seconds since the epoch.
    uint64_t initialize_action_time;
    // Bytes that the pool's checkpoint holds on it.
    uint64_t checkpoint_space;
    // Whether a resilver is deferred.
    bool resilver_deferred;
    // I/Os that took longer than the `zio_slow_io_ms` of the module.
    uint64_t slow_ios;
    // Errors while trimming.
    uint64_t trim_errors;
    // Whether the device cannot trim.
    bool trim_notsup;
    // Bytes trimmed.
    uint64_t trim_bytes_done;
    // Bytes to trim.
    uint64_t trim_bytes_est;
    // How far trimming got.
    enum rlibzfs_action_state trim_state;
    // When trimming last changed its state, in seconds since the epoch.
    uint64_t trim_action_time;
    // Bytes rebuilt.
    uint64_t rebuild_processed;
    // The ashift that it was configured with.
    uint64_t configured_ashift;
    // The device's logical ashift.
    uint64_t logical_ashift;
    // The device's physical ashift.
    uint64_t physical_ashift;
    // Whether nothing is allocated on it any more.
    bool noalloc;
    // The device's physical size.
    uint64_t pspace;
    // Direct I/O writes whose checksums did not verify.
    uint64_t dio_verify_errors;
};

// How often each range of values occurred. Entry `i` counts what was from 2^`i` up to 2^(`i` + 1), but the first entry
// also what was smaller, and the last what was larger.
struct rlibzfs_histogram {
    // The counts.
    const uint64_t *items;
    // How many there are.
    size_t count;
};

// The I/Os of a class that ZFS queues apart from the others. A histogram counts those that succeeded since the pool
// was imported.
struct rlibzfs_io_class_stats {
    // How many wait in the queue.
    uint64_t pending;
    // How many the device works on.
    uint64_t active;
    // By the nanoseconds that they waited in the queue.
    struct rlibzfs_histogram queue_wait;
    // Those issued on their own, by their bytes.
    struct rlibzfs_histogram individual_sizes;
    // Those that the queue put together from several, by their bytes.
    struct rlibzfs_histogram aggregated_sizes;
};

// The queues of a vdev's I/O as they were when the kernel answered, and histograms of the I/Os that succeeded since
// the pool was imported.
struct rlibzfs_vdev_io_stats {
    // Synchronous reads.
    struct rlibzfs_io_class_stats sync_read;
    // Synchronous writes.
    struct rlibzfs_io_class_stats sync_write;
    // Asynchronous reads.
    struct rlibzfs_io_class_stats async_read;
    // Asynchronous writes.
    struct rlibzfs_io_class_stats async_write;
    // The I/Os of scrubs and resilvers.
    struct rlibzfs_io_class_stats scrub;
    // Trims.
    struct rlibzfs_io_class_stats trim;
    // The I/Os of sequential rebuilds.
    struct rlibzfs_io_class_stats rebuild;
    // Reads by the nanoseconds from when they were queued until they were done.
    struct rlibzfs_histogram read_total_wait;
    // Writes by the nanoseconds from when they were queued until they were done.
    struct rlibzfs_histogram write_total_wait;
    // Reads by the nanoseconds that the device took.
    struct rlibzfs_histogram read_disk_wait;
    // Writes by the nanoseconds that the device took.
    struct rlibzfs_histogram write_disk_wait;
};

// The last or current sequential rebuild of a top-level vdev. Times are in seconds since the epoch.
struct rlibzfs_rebuild_stats {
    // How far it got.
    enum rlibzfs_rebuild_state state;
    // When it started.
    uint64_t start_time;
    // When it ended.
    uint64_t end_time;
    // Milliseconds that it ran.
    uint64_t scan_time_ms;
    // Allocated bytes that it scanned.
    uint64_t bytes_scanned;
    // Bytes that it read.
    uint64_t bytes_issued;
    // Bytes that it rebuilt.
    uint64_t bytes_rebuilt;
    // Bytes that it has to scan.
    uint64_t bytes_est;
    // Errors that it met.
    uint64_t errors;
    // Milliseconds that the current pass ran.
    uint64_t pass_time_ms;
    // Bytes that the current pass scanned.
    uint64_t pass_bytes_scanned;
    // Bytes that the current pass rebuilt.
    uint64_t pass_bytes_issued;
    // Bytes that the current pass skipped.
    uint64_t pass_bytes_skipped;
};

// A vdev in a pool's configuration.
struct rlibzfs_vdev {
    // The name that `zpool status` gives it, such as `mirror-0` or `sda1`, or `root-0` for the root of the tree.
    const char *name;
    // The type, such as `root`, `mirror`, `raidz`, `draid`, `disk`, `file`, `spare`, `replacing`, `hole` or
    // `indirect`.
    const char *vdev_type;
    // The type with its layout, such as `raidz2` or `draid2:4d:6c:0s`, and otherwise as `vdev_type`.
    const char *type_name;
    // The class of a top-level vdev, hot spare or cache device.
    enum rlibzfs_vdev_class vdev_class;
    // The position among its siblings.
    uint64_t id;
    // The GUID.
    uint64_t guid;
    // The path of a device, or NULL.
    const char *path;
    // The device id of a device, or NULL.
    const char *devid;
    // The physical path of a device, or NULL.
    const char *phys_path;
    // The path of a device's enclosure slot in sysfs, or NULL.
    const char *enc_sysfs_path;
    // Whether ZFS partitioned the whole disk.
    bool whole_disk;
    // Whether a top-level vdev is a log device.
    bool is_log;
    // Whether a top-level vdev is the hole that a removed log device left.
    bool is_hole;
    // The allocation class of a top-level vdev, `log`, `special` or `dedup`, or NULL.
    const char *alloc_bias;
    // The parity of a RAID-Z or dRAID vdev.
    uint64_t nparity;
    // The data disks in each redundancy group of a dRAID vdev.
    uint64_t draid_ndata;
    // The distributed spares of a dRAID vdev.
    uint64_t draid_nspares;
    // The redundancy groups of a dRAID vdev.
    uint64_t draid_ngroups;
    // The GUID of its top-level vdev, which for a distributed spare is the dRAID vdev that it belongs to.
    uint64_t top_guid;
    // The ashift of a top-level vdev.
    uint64_t ashift;
    // The size of a top-level vdev that can be allocated.
    uint64_t asize;
    // Whether the device was missing when the pool was imported.
    bool not_present;
    // Whether an administrator took it offline.
    bool offline;
    // Whether it is faulted across imports.
    bool faulted;
    // Whether it is degraded across imports.
    bool degraded;
    // Whether it was removed.
    bool removed;
    // Whether it is a hot spare in use.
    bool is_spare;
    // Whether it is a spare that will be detached once the vdev that it replaced is back.
    bool unspare;
    // Whether nothing is allocated on the top-level vdev any more.
    bool non_allocating;
    // Whether the top-level vdev is being removed.
    bool removing;
    // Whether the RAID-Z vdev is being expanded.
    bool raidz_expanding;
    // The transaction group that a resilver of it started in.
    uint64_t resilver_txg;
    // The transaction group that a rebuild of it started in.
    uint64_t rebuild_txg;
    // The statistics, or NULL in a label.
    const struct rlibzfs_vdev_stats *stats;
    // The queues and histograms of its I/O, or NULL unless `RLIBZFS_POOL_IO_STATS` was asked for.
    const struct rlibzfs_vdev_io_stats *io_stats;
    // The last or current sequential rebuild of a top-level vdev, or NULL.
    const struct rlibzfs_rebuild_stats *rebuild;
    // The vdevs beneath it.
    const struct rlibzfs_vdev *children;
    // How many there are, which is 0 for a device.
    size_t num_children;
};

// A label that ZFS wrote to a device, which says what the device is part of. It is as old as the last change of the
// pool's configuration that reached the device.
//
// A hot spare or cache device has only its GUID, its state, the version, its paths and, for a cache device, its
// ashift.
struct rlibzfs_vdev_label {
    // The device's GUID.
    uint64_t guid;
    // The pool's state when the label was written, or `RLIBZFS_POOL_STATE_SPARE` or `RLIBZFS_POOL_STATE_L2CACHE`.
    enum rlibzfs_pool_state state;
    // How many of the device's four labels hold the GUID.
    size_t copies;
    // The pool's version on disk, 5000 once it has feature flags.
    uint64_t version;
    // The pool's name, or NULL.
    const char *pool;
    // The pool's GUID.
    uint64_t pool_guid;
    // The transaction group that the label was written in.
    uint64_t txg;
    // The id of the host that had the pool imported.
    uint64_t hostid;
    // The name of that host, or NULL.
    const char *hostname;
    // The pool's `comment` property, or NULL.
    const char *comment;
    // The pool's `compatibility` property, or NULL.
    const char *compatibility;
    // The GUID of the top-level vdev that the device is part of.
    uint64_t top_guid;
    // How many top-level vdevs the pool has, with the holes that removed ones left.
    uint64_t vdev_children;
    // The top-level vdev that the device is part of, or NULL.
    const struct rlibzfs_vdev *vdev_tree;
    // The path of a hot spare or cache device, or NULL. That of any other is in `vdev_tree`.
    const char *path;
    // The device id of a hot spare or cache device, or NULL.
    const char *devid;
    // The physical path of a hot spare or cache device, or NULL.
    const char *phys_path;
    // The ashift of a cache device.
    uint64_t ashift;
};

// How `name` names a vdev.
struct rlibzfs_vdev_name_args {
    // Names a device after the path that its symbolic links lead to.
    bool follow_links;
    // Names a disk by its whole path, such as `/dev/sda1` rather than `sda1`.
    bool full_path;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// The name of a health, such as `ONLINE`, or NULL for `RLIBZFS_HEALTH_NONE`. It is not freed.
const char *rlibzfs_health_name(enum rlibzfs_health health);

// The name of a vdev's state, such as `CANT_OPEN`, or `ONLINE` for a healthy one as `zpool status` shows it. It is
// NULL for a state that is not listed, and it is not freed.
const char *rlibzfs_vdev_state_name(enum rlibzfs_vdev_state state);

// The name of a class, such as `special`, or NULL for `RLIBZFS_VDEV_CLASS_NONE`. It is not freed.
const char *rlibzfs_vdev_class_name(enum rlibzfs_vdev_class vdev_class);

// Reads the properties of a vdev, as `zpool get all POOL VDEV` shows them.
struct rlibzfs_props *rlibzfs_vdev_properties(const struct rlibzfs *zfs,
                                              const struct rlibzfs_vdev_properties_args *args);

// Reads the label of a device or file, which is open for reading. It returns NULL with `errno` 0 for one that is part
// of no pool, such as one that was detached.
//
// ZFS writes to a block device past the page cache, so open one with `O_DIRECT`.
struct rlibzfs_vdev_label *rlibzfs_read_vdev_label(int device);

// Clears the labels of a device or file, which is open for reading and writing, as `zpool labelclear -f` does, so that
// no pool is found on it. `num_cleared` gets how many of its four labels it cleared. It leaves anything that is no
// label of ZFS as it is, but does not check whether a pool uses the device. Open a block device with `O_EXCL`, which
// fails for one of an imported pool, and with `O_DIRECT`, since ZFS writes to it past the page cache.
int rlibzfs_clear_vdev_label(int device,
                             size_t *num_cleared);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_VDEV_H */
