/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_POOL_H
#define TRUENAS_RLIBZFS_POOL_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"
#include "key.h"
#include "props.h"
#include "vdev.h"

// For `want` and `mask`: the configuration with the statistics of each vdev, the state of each feature and the health.
#define RLIBZFS_POOL_CONFIG 1

// For `want` and `mask`: the user properties, whose names hold a colon.
#define RLIBZFS_POOL_USER_PROPS 2

// For `want` and `mask`: the status that `zpool status` explains. It brings the configuration, and reads the pool's
// properties, the host id and the files that the `compatibility` property names.
#define RLIBZFS_POOL_STATUS 4

// For `want` and `mask`: the queues and histograms of each vdev's I/O. It brings the configuration.
#define RLIBZFS_POOL_IO_STATS 8

// Why `zpool status` calls a pool out, with the numbers of libzfs's `zpool_status_t`.
enum rlibzfs_pool_status {
    // The cache file is corrupt.
    RLIBZFS_POOL_STATUS_CORRUPT_CACHE = 0,
    // A device is missing, and the pool has the redundancy to go on.
    RLIBZFS_POOL_STATUS_MISSING_DEV_R = 1,
    // A device is missing, and the pool does not have the redundancy to go on.
    RLIBZFS_POOL_STATUS_MISSING_DEV_NR = 2,
    // A device's label is corrupt, and the pool has the redundancy to go on.
    RLIBZFS_POOL_STATUS_CORRUPT_LABEL_R = 3,
    // A device's label is corrupt, and the pool does not have the redundancy to go on.
    RLIBZFS_POOL_STATUS_CORRUPT_LABEL_NR = 4,
    // The sum of the vdevs' GUIDs does not match the label.
    RLIBZFS_POOL_STATUS_BAD_GUID_SUM = 5,
    // The pool's metadata is corrupt.
    RLIBZFS_POOL_STATUS_CORRUPT_POOL = 6,
    // The error log has entries.
    RLIBZFS_POOL_STATUS_CORRUPT_DATA = 7,
    // A device is degraded or has errors.
    RLIBZFS_POOL_STATUS_FAILING_DEV = 8,
    // The pool's version is newer than the module's.
    RLIBZFS_POOL_STATUS_VERSION_NEWER = 9,
    // Another host used the pool last.
    RLIBZFS_POOL_STATUS_HOSTID_MISMATCH = 10,
    // Multihost protection found the pool active on another host.
    RLIBZFS_POOL_STATUS_HOSTID_ACTIVE = 11,
    // Multihost protection needs a host id, and the system has none.
    RLIBZFS_POOL_STATUS_HOSTID_REQUIRED = 12,
    // I/O is suspended, and waits for the devices to come back.
    RLIBZFS_POOL_STATUS_IO_FAILURE_WAIT = 13,
    // I/O is suspended, and new writes fail.
    RLIBZFS_POOL_STATUS_IO_FAILURE_CONTINUE = 14,
    // Multihost protection suspended I/O.
    RLIBZFS_POOL_STATUS_IO_FAILURE_MMP = 15,
    // The intent log could not be read.
    RLIBZFS_POOL_STATUS_BAD_LOG = 16,
    // The pool has an erratum, which `errata` of its configuration tells.
    RLIBZFS_POOL_STATUS_ERRATA = 17,
    // The pool uses features that the module cannot read.
    RLIBZFS_POOL_STATUS_UNSUP_FEAT_READ = 18,
    // The pool uses features that the module cannot write, so it can only be imported read-only.
    RLIBZFS_POOL_STATUS_UNSUP_FEAT_WRITE = 19,
    // A device is faulted, and the pool has the redundancy to go on.
    RLIBZFS_POOL_STATUS_FAULTED_DEV_R = 20,
    // A device is faulted, and the pool does not have the redundancy to go on.
    RLIBZFS_POOL_STATUS_FAULTED_DEV_NR = 21,
    // The pool's version is older than feature flags.
    RLIBZFS_POOL_STATUS_VERSION_OLDER = 22,
    // The pool has not enabled every feature that its `compatibility` property allows.
    RLIBZFS_POOL_STATUS_FEAT_DISABLED = 23,
    // A resilver is running.
    RLIBZFS_POOL_STATUS_RESILVERING = 24,
    // A device is offline.
    RLIBZFS_POOL_STATUS_OFFLINE_DEV = 25,
    // A device was removed.
    RLIBZFS_POOL_STATUS_REMOVED_DEV = 26,
    // A sequential rebuild is running.
    RLIBZFS_POOL_STATUS_REBUILDING = 27,
    // A sequential rebuild finished after the last scrub, so the pool needs one.
    RLIBZFS_POOL_STATUS_REBUILD_SCRUB = 28,
    // A vdev's ashift is smaller than the sectors of its device.
    RLIBZFS_POOL_STATUS_NON_NATIVE_ASHIFT = 29,
    // The files that the `compatibility` property names could not be read.
    RLIBZFS_POOL_STATUS_COMPATIBILITY_ERR = 30,
    // The pool enabled features that its `compatibility` property does not allow.
    RLIBZFS_POOL_STATUS_INCOMPATIBLE_FEAT = 31,
    // Nothing is wrong.
    RLIBZFS_POOL_STATUS_OK = 32,
};

// What a scan does.
enum rlibzfs_scan_func {
    // Nothing.
    RLIBZFS_SCAN_FUNC_NONE = 0,
    // A scrub.
    RLIBZFS_SCAN_FUNC_SCRUB = 1,
    // A resilver.
    RLIBZFS_SCAN_FUNC_RESILVER = 2,
    // A scrub of the blocks in the error log.
    RLIBZFS_SCAN_FUNC_ERRORSCRUB = 3,
};

// How far a scan, a removal or an expansion got.
enum rlibzfs_scan_state {
    // It never ran.
    RLIBZFS_SCAN_STATE_NONE = 0,
    // It is running.
    RLIBZFS_SCAN_STATE_SCANNING = 1,
    // It finished.
    RLIBZFS_SCAN_STATE_FINISHED = 2,
    // It was canceled.
    RLIBZFS_SCAN_STATE_CANCELED = 3,
    // It is scrubbing the blocks in the error log.
    RLIBZFS_SCAN_STATE_ERRORSCRUBBING = 4,
};

// The state of a pool's checkpoint.
enum rlibzfs_checkpoint_state {
    // There is none.
    RLIBZFS_CHECKPOINT_STATE_NONE = 0,
    // It exists.
    RLIBZFS_CHECKPOINT_STATE_EXISTS = 1,
    // It is being discarded.
    RLIBZFS_CHECKPOINT_STATE_DISCARDING = 2,
};

// The state of a pool feature.
enum rlibzfs_feature_state {
    // The pool has not enabled it.
    RLIBZFS_FEATURE_STATE_DISABLED = 0,
    // The pool enabled it, and nothing uses it yet.
    RLIBZFS_FEATURE_STATE_ENABLED = 1,
    // Something uses it, so the pool needs it.
    RLIBZFS_FEATURE_STATE_ACTIVE = 2,
};

// How a new vdev uses its devices.
enum rlibzfs_vdev_layout {
    // One device on its own.
    RLIBZFS_VDEV_LAYOUT_DEVICE = 0,
    // A mirror.
    RLIBZFS_VDEV_LAYOUT_MIRROR = 1,
    // A RAID-Z that can lose one device.
    RLIBZFS_VDEV_LAYOUT_RAIDZ1 = 2,
    // A RAID-Z that can lose two devices.
    RLIBZFS_VDEV_LAYOUT_RAIDZ2 = 3,
    // A RAID-Z that can lose three devices.
    RLIBZFS_VDEV_LAYOUT_RAIDZ3 = 4,
    // A dRAID that can lose one device.
    RLIBZFS_VDEV_LAYOUT_DRAID1 = 5,
    // A dRAID that can lose two devices.
    RLIBZFS_VDEV_LAYOUT_DRAID2 = 6,
    // A dRAID that can lose three devices.
    RLIBZFS_VDEV_LAYOUT_DRAID3 = 7,
};

// What `rlibzfs_scan_pool()` starts or stops.
enum rlibzfs_pool_scan {
    // Starts a scrub, or resumes the one that is paused.
    RLIBZFS_POOL_SCAN_SCRUB = 1,
    // Scrubs what was written since the last scrub ended.
    RLIBZFS_POOL_SCAN_SCRUB_FROM_LAST_TXG = 2,
    // Scrubs the blocks in the error log, or resumes the error scrub that is paused.
    RLIBZFS_POOL_SCAN_ERROR_SCRUB = 3,
    // Pauses the scrub or error scrub that is running, if there is one.
    RLIBZFS_POOL_SCAN_PAUSE = 4,
    // Stops the scrub or error scrub that is running or paused.
    RLIBZFS_POOL_SCAN_STOP = 5,
    // Resilvers the devices that need it, and starts a resilver that is running over again.
    RLIBZFS_POOL_SCAN_RESILVER = 6,
};

// What `rlibzfs_trim_pool()` does.
enum rlibzfs_pool_trim {
    // Trims the free space of each device, from where its trim stopped if that is suspended.
    RLIBZFS_POOL_TRIM_START = 1,
    // Suspends the trims that are running.
    RLIBZFS_POOL_TRIM_SUSPEND = 2,
    // Cancels the trims that are running or suspended.
    RLIBZFS_POOL_TRIM_CANCEL = 3,
};

// Something that goes on in a pool.
enum rlibzfs_wait_activity {
    // The discard of the checkpoint.
    RLIBZFS_WAIT_ACTIVITY_CHECKPOINT_DISCARD = 1,
    // The freeing of what destroyed resources held.
    RLIBZFS_WAIT_ACTIVITY_FREE = 2,
    // The initializing of vdevs.
    RLIBZFS_WAIT_ACTIVITY_INITIALIZE = 3,
    // The replacing of devices.
    RLIBZFS_WAIT_ACTIVITY_REPLACE = 4,
    // The removal of a vdev.
    RLIBZFS_WAIT_ACTIVITY_REMOVE = 5,
    // A resilver.
    RLIBZFS_WAIT_ACTIVITY_RESILVER = 6,
    // A scrub.
    RLIBZFS_WAIT_ACTIVITY_SCRUB = 7,
    // The trimming of vdevs.
    RLIBZFS_WAIT_ACTIVITY_TRIM = 8,
    // The expansion of a RAID-Z.
    RLIBZFS_WAIT_ACTIVITY_RAIDZ_EXPAND = 9,
};

// A listing of the pools that a search found.
struct rlibzfs_importable_pools;

// A listing of imported pools.
struct rlibzfs_pools;

// The last or current scrub or resilver of a pool. Times are in seconds since the epoch.
struct rlibzfs_scan_stats {
    // What it does.
    enum rlibzfs_scan_func func;
    // How far it got.
    enum rlibzfs_scan_state state;
    // How much of a running one is done, in percent as `zpool status` shows it, or -1 when none is running.
    double percent_done;
    // When it started.
    uint64_t start_time;
    // When it ended.
    uint64_t end_time;
    // Bytes that it has to scan.
    uint64_t to_examine;
    // Bytes that it found.
    uint64_t examined;
    // Bytes that it skipped.
    uint64_t skipped;
    // Bytes that it repaired or resilvered.
    uint64_t processed;
    // Errors that it met.
    uint64_t errors;
    // Bytes that it found in the current pass.
    uint64_t pass_exam;
    // When the current pass started.
    uint64_t pass_start;
    // When a paused scrub was paused, or 0.
    uint64_t pass_scrub_pause;
    // Seconds that the scrub was paused in the current pass.
    uint64_t pass_scrub_spent_paused;
    // Bytes issued in the current pass.
    uint64_t pass_issued;
    // Bytes issued.
    uint64_t issued;
    // What the last error scrub did.
    enum rlibzfs_scan_func error_scrub_func;
    // How far the error scrub got.
    enum rlibzfs_scan_state error_scrub_state;
    // When the error scrub started.
    uint64_t error_scrub_start;
    // When the error scrub ended.
    uint64_t error_scrub_end;
    // Error blocks that the error scrub issued I/O for.
    uint64_t error_scrub_examined;
    // Error blocks that are left to it.
    uint64_t error_scrub_to_be_examined;
    // When a paused error scrub was paused, or 0.
    uint64_t pass_error_scrub_pause;
};

// The last or current removal of a top-level vdev. Times are in seconds since the epoch.
struct rlibzfs_removal_stats {
    // How far it got.
    enum rlibzfs_scan_state state;
    // The id of the vdev.
    uint64_t removing_vdev;
    // When it started.
    uint64_t start_time;
    // When it ended.
    uint64_t end_time;
    // Bytes that it has to copy.
    uint64_t to_copy;
    // Bytes that it copied.
    uint64_t copied;
    // Bytes of memory that the mappings of every removed vdev take.
    uint64_t mapping_memory;
};

// A pool's checkpoint.
struct rlibzfs_checkpoint_stats {
    // Its state.
    enum rlibzfs_checkpoint_state state;
    // When it was taken or its discard started, in seconds since the epoch.
    uint64_t start_time;
    // Bytes that it holds.
    uint64_t space;
};

// The last or current expansion of a RAID-Z vdev. Times are in seconds since the epoch.
struct rlibzfs_raidz_expand_stats {
    // How far it got.
    enum rlibzfs_scan_state state;
    // The id of the vdev.
    uint64_t expanding_vdev;
    // When it started.
    uint64_t start_time;
    // When it ended.
    uint64_t end_time;
    // Bytes that it has to move.
    uint64_t to_reflow;
    // Bytes that it moved.
    uint64_t reflowed;
    // Whether it waits for a resilver.
    bool waiting_for_resilver;
};

// How many times a pool uses a feature that it enabled.
struct rlibzfs_feature_stat {
    // The feature's GUID.
    const char *guid;
    // How many times it is used. A feature is active unless this is 0.
    uint64_t refcount;
};

// The configuration of a pool, with the statistics of its vdevs.
struct rlibzfs_pool_config {
    // The pool's name.
    const char *name;
    // The pool's GUID.
    uint64_t guid;
    // The pool's state.
    enum rlibzfs_pool_state state;
    // The version on disk, 5000 once the pool has feature flags.
    uint64_t version;
    // The transaction group that the configuration was written in.
    uint64_t txg;
    // The id of the host that imported the pool.
    uint64_t hostid;
    // The name of that host, or NULL.
    const char *hostname;
    // The `comment` property, or NULL.
    const char *comment;
    // The `compatibility` property, or NULL.
    const char *compatibility;
    // The `bootfs` property of a pool that is not imported, or NULL.
    const char *bootfs;
    // When a pool that is not imported was last written to, in seconds since the epoch.
    uint64_t timestamp;
    // The number of the erratum that the pool has, or 0.
    uint64_t errata;
    // How many entries the pool's error log has.
    uint64_t error_count;
    // The failure mode that the pool was suspended with, if it is suspended.
    uint64_t suspended;
    // Why the pool was suspended: 1 for I/O errors, 2 for multihost protection.
    uint64_t suspended_reason;
    // The root of the tree of vdevs.
    struct rlibzfs_vdev vdev_tree;
    // The hot spares.
    const struct rlibzfs_vdev *spares;
    // How many there are.
    size_t num_spares;
    // The cache devices.
    const struct rlibzfs_vdev *l2cache;
    // How many there are.
    size_t num_l2cache;
    // The last or current scrub or resilver, or NULL.
    const struct rlibzfs_scan_stats *scan;
    // The last or current removal of a top-level vdev, or NULL.
    const struct rlibzfs_removal_stats *removal;
    // The checkpoint, or NULL.
    const struct rlibzfs_checkpoint_stats *checkpoint;
    // The last or current expansion of a RAID-Z vdev, or NULL.
    const struct rlibzfs_raidz_expand_stats *raidz_expand;
    // The GUIDs of the features that a module needs to read the pool.
    const char *const *features_for_read;
    // How many there are.
    size_t num_features_for_read;
    // How many times each enabled feature is used.
    const struct rlibzfs_feature_stat *feature_stats;
    // How many there are.
    size_t num_feature_stats;
    // What the kernel learned while it tried to load a pool that is not imported or that it could not open.
    struct rlibzfs_nvlist load_info;
};

// A pool's status with what `zpool status` says about it, or `zpool import` about a pool that is not imported.
struct rlibzfs_pool_status_info {
    // The status.
    enum rlibzfs_pool_status status;
    // The message id, such as `ZFS-8000-8A`, or NULL.
    const char *msgid;
    // Whether it reports errors that an administrator can repair without a restore from backup.
    bool is_recoverable_error;
    // Whether it reports errors that take a restore from backup.
    bool is_unrecoverable_error;
    // Whether the pool's I/O is suspended.
    bool is_suspended;
    // Why the pool is called out, or NULL when nothing is said of the status.
    const char *reason;
    // What to do about it, or NULL.
    const char *action;
    // The page of the OpenZFS documentation on it, or NULL.
    const char *url;
};

// A feature of a pool.
struct rlibzfs_pool_feature_state {
    // The feature's name, or the GUID of one that the pool enabled and the library does not know.
    const char *name;
    // Its state.
    enum rlibzfs_feature_state state;
};

// An imported pool.
struct rlibzfs_pool {
    // The name.
    const char *name;
    // The parts of `want` that came, as `RLIBZFS_POOL_*` added up.
    uint32_t mask;
    // The configuration, or NULL unless `RLIBZFS_POOL_CONFIG` is in `mask`.
    const struct rlibzfs_pool_config *config;
    // Why the kernel could not open the pool, such as `EIO` for a faulted one, when it still had the configuration to
    // return, or 0.
    int errnum;
    // The health, which comes with the configuration.
    enum rlibzfs_health health;
    // The properties that were asked for, or NULL when none was or the kernel could not open the pool to read them.
    const struct rlibzfs_props *props;
    // The status, or NULL unless `RLIBZFS_POOL_STATUS` is in `mask`.
    const struct rlibzfs_pool_status_info *status;
    // The state of every feature that the library knows or the pool enabled, which comes with the configuration.
    const struct rlibzfs_pool_feature_state *features;
    // How many there are.
    size_t num_features;
};

// What `rlibzfs_pool()` reads.
struct rlibzfs_pool_args {
    // The pool's name. It has to be given.
    const char *name;
    // The names of the properties to read. Any of them costs the one ioctl that reads them all.
    const char *const *props;
    // How many there are.
    size_t num_props;
    // Reads every property, whatever `props` names.
    bool all_props;
    // What else to read, as `RLIBZFS_POOL_*` added up.
    uint32_t want;
    // How to name the vdevs.
    struct rlibzfs_vdev_name_args vdev_names;
};

// What `rlibzfs_pools()` reads of each pool.
struct rlibzfs_pools_args {
    // The names of the properties to read, as for `rlibzfs_pool()`.
    const char *const *props;
    // How many there are.
    size_t num_props;
    // Reads every property, whatever `props` names.
    bool all_props;
    // What else to read, as `RLIBZFS_POOL_*` added up.
    uint32_t want;
    // How to name the vdevs.
    struct rlibzfs_vdev_name_args vdev_names;
};

// A device to make a vdev of.
struct rlibzfs_new_device {
    // Its absolute path. It has to be given.
    const char *path;
    // Whether it is a file, which has to exist, rather than a disk or a partition. A whole disk is used as it is, with
    // no partition table written.
    bool is_file;
};

// A new top-level vdev.
struct rlibzfs_vdev_spec {
    // How it uses its devices.
    enum rlibzfs_vdev_layout layout;
    // Its devices.
    const struct rlibzfs_new_device *devices;
    // How many there are.
    size_t num_devices;
    // For a dRAID only, how many devices of a redundancy group hold data, or 0 for what the devices leave after the
    // parity and the spares, at most 8.
    uint64_t draid_data;
    // For a dRAID only, how many distributed spares it has, at most 100.
    uint64_t draid_spares;
};

// The new vdevs of a pool, by what they hold.
struct rlibzfs_pool_vdevs {
    // Those that hold the data. A new pool has to have one.
    const struct rlibzfs_vdev_spec *storage;
    // How many there are.
    size_t num_storage;
    // Those of the intent log, each a device or a mirror.
    const struct rlibzfs_vdev_spec *log;
    // How many there are.
    size_t num_log;
    // Those for metadata and small blocks, none a dRAID.
    const struct rlibzfs_vdev_spec *special;
    // How many there are.
    size_t num_special;
    // Those for the dedup table, none a dRAID.
    const struct rlibzfs_vdev_spec *dedup;
    // How many there are.
    size_t num_dedup;
    // The cache devices.
    const struct rlibzfs_new_device *cache;
    // How many there are.
    size_t num_cache;
    // The hot spares.
    const struct rlibzfs_new_device *spares;
    // How many there are.
    size_t num_spares;
};

// What `rlibzfs_create_pool()` creates.
struct rlibzfs_create_pool_args {
    // The name. It has to be given.
    const char *name;
    // The vdevs.
    struct rlibzfs_pool_vdevs vdevs;
    // The pool properties to set.
    const struct rlibzfs_new_prop *props;
    // How many there are.
    size_t num_props;
    // The names of features to enable, such as `zstd_compress`. Those that the module supports and the
    // `compatibility` property allows are enabled without it.
    const char *const *features;
    // How many there are.
    size_t num_features;
    // The names of features to leave disabled.
    const char *const *disabled_features;
    // How many there are.
    size_t num_disabled_features;
    // The properties to set on the root dataset.
    const struct rlibzfs_new_prop *root_props;
    // How many there are.
    size_t num_root_props;
    // The key that makes the root dataset an encryption root, or NULL for one that is not encrypted.
    const struct rlibzfs_new_encryption *encryption;
    // Skips the checks that the storage vdevs are alike, that each can lose a device unless it is a single one, that a
    // mirror has at most 4 devices and a RAID-Z at most 15, and that the special and dedup vdevs can lose a device
    // where the storage vdevs can.
    bool force;
    // Checks everything that can be checked without the kernel, and creates nothing.
    bool dry_run;
    // Mounts the root dataset where its `mountpoint` says, unless its `canmount` is not `on`.
    bool mount;
};

// What `rlibzfs_destroy_pool()` destroys.
struct rlibzfs_destroy_pool_args {
    // The pool. It has to be given.
    const char *name;
    // Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted.
    bool force;
};

// What `rlibzfs_importable_pools()` looks for.
struct rlibzfs_importable_pools_args {
    // The devices and files to look at, and the directories to look at each device and file of, as with
    // `zpool import -d`. NULL is for the block devices in the directories that `zpool import -s` searches. A path that
    // does not exist is passed over.
    const char *const *paths;
    // How many there are.
    size_t num_paths;
    // A cache file to find the pools in instead, such as `/etc/zfs/zpool.cache`, or NULL.
    const char *cache_file;
    // The name of the pool to look for, which several pools can share, or NULL for each pool.
    const char *pool_name;
    // The GUID of the pool to look for, or 0.
    uint64_t pool_guid;
    // Finds destroyed pools too. The `state` in the configuration of one is `RLIBZFS_POOL_STATE_DESTROYED`.
    bool destroyed;
    // How to name the vdevs.
    struct rlibzfs_vdev_name_args vdev_names;
};

// A pool that is not imported.
struct rlibzfs_importable_pool {
    // The name.
    const char *name;
    // The GUID.
    uint64_t guid;
    // The configuration that the kernel made out when it tried to load the pool, with the state of each vdev. The host
    // is the one that last had the pool imported.
    struct rlibzfs_pool_config config;
    // The health that the pool would have once it is imported.
    enum rlibzfs_health health;
    // The status, with what `zpool import` says about it and about whether the pool can be imported.
    struct rlibzfs_pool_status_info status;
    // The library's own form of the pool, which `rlibzfs_import_pool()` uses.
    const void *object;
};

// What `rlibzfs_import_pool()` imports.
struct rlibzfs_import_pool_args {
    // The pool, as `rlibzfs_importable_pools_read()` returned it, before the next read or the close. It has to be
    // given.
    const struct rlibzfs_importable_pool *pool;
    // The name to give it, or NULL for the one that it has.
    const char *new_name;
    // Gives it `new_name` only until it is exported. Its devices and the cache file keep the name that it had.
    bool temporary;
    // The pool properties to set. `altroot` and `readonly` last until the pool is exported.
    const struct rlibzfs_new_prop *props;
    // How many there are.
    size_t num_props;
    // The names of features to enable, such as `zstd_compress`.
    const char *const *features;
    // How many there are.
    size_t num_features;
    // Imports a pool that another host had imported and did not export. Two hosts that have a pool imported at the
    // same time destroy it.
    bool force;
    // Imports a pool whose log devices are missing, without the last seconds of synchronous writes that they can hold.
    bool allow_missing_log;
};

// What `rlibzfs_export_pool()` exports.
struct rlibzfs_export_pool_args {
    // The pool. It has to be given.
    const char *name;
    // Exports a pool that uses a hot spare it shares with another pool, and unmounts with `MNT_FORCE`. ZFS on Linux
    // ignores that, so what is busy stays mounted.
    bool force;
};

// What `rlibzfs_set_pool_properties()` sets.
struct rlibzfs_set_pool_properties_args {
    // The pool. It has to be given.
    const char *pool;
    // The properties to set. A property that is given twice takes its last value.
    const struct rlibzfs_new_prop *props;
    // How many there are.
    size_t num_props;
    // The names of features to enable, such as `zstd_compress`.
    const char *const *features;
    // How many there are.
    size_t num_features;
};

// What `rlibzfs_online_device()` brings online.
struct rlibzfs_online_device_args {
    // The pool. It has to be given.
    const char *pool;
    // The device. It has to be given.
    const char *device;
    // Grows the top-level vdev of the device to what its devices hold, as `zpool online -e` does. The partitions of a
    // disk are left as they are.
    bool expand;
};

// What `rlibzfs_offline_device()` takes offline.
struct rlibzfs_offline_device_args {
    // The pool. It has to be given.
    const char *pool;
    // The device. It has to be given.
    const char *device;
    // Lets the device come back online when the pool is next imported.
    bool temporary;
};

// What `rlibzfs_clear_pool_errors()` clears.
struct rlibzfs_clear_pool_errors_args {
    // The pool. It has to be given.
    const char *pool;
    // The device, or NULL for every device of the pool. Finding one can block while the pool is suspended.
    const char *device;
};

// What `rlibzfs_scan_pool()` scans.
struct rlibzfs_scan_pool_args {
    // The pool. It has to be given.
    const char *pool;
    // What to do. It has to be given.
    enum rlibzfs_pool_scan scan;
};

// What `rlibzfs_trim_pool()` trims.
struct rlibzfs_trim_pool_args {
    // The pool. It has to be given.
    const char *pool;
    // The devices, or none for the whole pool.
    const char *const *devices;
    // How many there are.
    size_t num_devices;
    // What to do. It has to be given.
    enum rlibzfs_pool_trim trim;
    // For a start only, the most bytes to trim each second on each device, or 0 for no limit. A suspended trim that
    // goes on with 0 keeps the limit that it had.
    uint64_t rate;
    // For a start only, has the devices erase what they trim, which few of them can.
    bool secure;
};

// What `rlibzfs_wait_for_activity()` waits for.
struct rlibzfs_wait_for_activity_args {
    // The pool. It has to be given.
    const char *pool;
    // The activity. It has to be given.
    enum rlibzfs_wait_activity activity;
    // For initializing and trimming only, the GUID of the vdev, or 0 for every vdev.
    uint64_t vdev_guid;
};

// What `rlibzfs_prune_dedup_table()` prunes, which is given in one of `percentage` and `older_than_days`.
struct rlibzfs_prune_dedup_table_args {
    // The pool. It has to be given.
    const char *pool;
    // The percentage of the unique entries to prune, the oldest first, from 1 to 100.
    uint32_t percentage;
    // The age in days from which on a unique entry is pruned, at least 1.
    uint64_t older_than_days;
};

// What `rlibzfs_upgrade_pool()` upgrades.
struct rlibzfs_upgrade_pool_args {
    // The pool. It has to be given.
    const char *pool;
    // Only works out what there is to upgrade.
    bool dry_run;
};

// What an upgrade changed in a pool, or would change. A pool that has nothing to upgrade has neither.
struct rlibzfs_pool_upgrade {
    // Whether the pool moves from an old version to feature flags.
    bool feature_flags;
    // The names of the features that are enabled.
    const char *const *features;
    // How many there are.
    size_t num_features;
};

// What `rlibzfs_add_vdevs()` adds.
struct rlibzfs_add_vdevs_args {
    // The pool. It has to be given.
    const char *pool;
    // The vdevs.
    struct rlibzfs_pool_vdevs vdevs;
    // Skips the checks that the storage vdevs are like those of the pool, that they are not too wide, that the special
    // and dedup vdevs can lose a device where the storage vdevs can, and that the sector size is the pool's.
    bool force;
    // Checks the vdevs against the pool, and adds nothing.
    bool dry_run;
};

// What `rlibzfs_attach_vdev()` attaches.
struct rlibzfs_attach_vdev_args {
    // The pool. It has to be given.
    const char *pool;
    // What to attach to, which is a RAID-Z, a device on its own or one of a mirror. It has to be given.
    const char *device;
    // The new device.
    struct rlibzfs_new_device new_device;
    // Copies the data in the order of its blocks and checks it in a scrub afterwards, as `zpool attach -s` does,
    // rather than resilver. Only a mirror takes it.
    bool rebuild;
    // Attaches to a mirror that has 4 devices already, or to a RAID-Z that has 15.
    bool force;
};

// What `rlibzfs_replace_vdev()` replaces.
struct rlibzfs_replace_vdev_args {
    // The pool. It has to be given.
    const char *pool;
    // The device to replace. It has to be given.
    const char *device;
    // The new device. Its path is NULL for the disk or file that is now at the path of the old one.
    struct rlibzfs_new_device new_device;
    // Copies the data in the order of its blocks, as for `rlibzfs_attach_vdev()`.
    bool rebuild;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// The name of a status in libzfs, such as `ZPOOL_STATUS_FEAT_DISABLED`, or NULL for one that is not listed. It is not
// freed.
const char *rlibzfs_pool_status_name(enum rlibzfs_pool_status status);

// The name of what a scan does, such as `SCRUB`, or NULL for a number that is not listed. It is not freed.
const char *rlibzfs_scan_func_name(enum rlibzfs_scan_func func);

// The name of how far a scan got, such as `FINISHED`, or NULL for a number that is not listed. It is not freed.
const char *rlibzfs_scan_state_name(enum rlibzfs_scan_state state);

// Reads one imported pool. With nothing asked for it only looks the name up. It can block while the pool's I/O is
// suspended.
struct rlibzfs_pool *rlibzfs_pool(const struct rlibzfs *zfs,
                                  const struct rlibzfs_pool_args *args);

// Whether an imported pool has the name, which one that is faulted or suspended has too.
int rlibzfs_pool_exists(const struct rlibzfs *zfs, const char *name, bool *exists);

// The names of the imported pools.
struct rlibzfs_names *rlibzfs_pool_names(const struct rlibzfs *zfs);

// Lists the imported pools. After an item that failed it goes on with the next pool.
struct rlibzfs_pools *rlibzfs_pools(const struct rlibzfs *zfs,
                                    const struct rlibzfs_pools_args *args);

// The next pool, which lasts until the next read or the close.
const struct rlibzfs_pool *rlibzfs_pools_read(struct rlibzfs_pools *list);

// Ends a listing. NULL is ignored.
void rlibzfs_pools_close(struct rlibzfs_pools *list);

// Creates a pool and its root dataset, as `zpool create` does. Nothing is shared.
int rlibzfs_create_pool(const struct rlibzfs *zfs, const struct rlibzfs_create_pool_args *args);

// Destroys a pool, as `zpool destroy` does. It unmounts everything in the pool first. It fails with `EBUSY` while a
// resource of the pool is open, such as a volume.
int rlibzfs_destroy_pool(const struct rlibzfs *zfs,
                         const struct rlibzfs_destroy_pool_args *args);

// Looks for the pools that could be imported, as `zpool import` does, and lists them. Reading a pool has the kernel
// try to load it, which writes nothing but can take seconds. After an item that failed the listing goes on with the
// next pool. It needs root.
struct rlibzfs_importable_pools *rlibzfs_importable_pools(const struct rlibzfs *zfs,
                                                          const struct rlibzfs_importable_pools_args *args);

// The next pool, which lasts until the next read or the close.
const struct rlibzfs_importable_pool *rlibzfs_importable_pools_read(struct rlibzfs_importable_pools *list);

// Ends a listing. NULL is ignored.
void rlibzfs_importable_pools_close(struct rlibzfs_importable_pools *list);

// Imports a pool, as `zpool import -N` does. It mounts nothing and loads no key.
int rlibzfs_import_pool(const struct rlibzfs *zfs, const struct rlibzfs_import_pool_args *args);

// Exports a pool, as `zpool export` does, so that any host can import it. It unmounts everything in the pool first,
// and unloads its keys. It fails with `EBUSY` while a resource of the pool is open, such as a volume.
int rlibzfs_export_pool(const struct rlibzfs *zfs,
                        const struct rlibzfs_export_pool_args *args);

// Sets properties of a pool and enables features, as `zpool set` does. All of them are set or none is, but a
// `cachefile` that is given with others is set after them.
int rlibzfs_set_pool_properties(const struct rlibzfs *zfs,
                                const struct rlibzfs_set_pool_properties_args *args);

// Brings a device online, as `zpool online` does. `state` gets the state that it is in then, which is
// `RLIBZFS_VDEV_STATE_HEALTHY` unless the device is missing or damaged.
int rlibzfs_online_device(const struct rlibzfs *zfs,
                          const struct rlibzfs_online_device_args *args,
                          enum rlibzfs_vdev_state *state);

// Takes a device offline, as `zpool offline` does. It fails with `EBUSY` for one that the pool needs.
int rlibzfs_offline_device(const struct rlibzfs *zfs,
                           const struct rlibzfs_offline_device_args *args);

// Clears the error counts of a pool's devices, brings those back online that faulted for errors, and resumes a
// suspended pool, as `zpool clear` does.
int rlibzfs_clear_pool_errors(const struct rlibzfs *zfs,
                              const struct rlibzfs_clear_pool_errors_args *args);

// Starts or stops a scrub or resilver, as `zpool scrub` and `zpool resilver` do. What it starts goes on after the call
// returns. When another scan or a rebuild is in the way, the code of the error says which, such as
// `RLIBZFS_E_POOL_SCRUBBING`.
int rlibzfs_scan_pool(const struct rlibzfs *zfs,
                      const struct rlibzfs_scan_pool_args *args);

// Starts, suspends or cancels the trims of a pool's devices, as `zpool trim` does. A trim that it starts goes on after
// the call returns. When `failures` lists devices, the others did as asked.
int rlibzfs_trim_pool(const struct rlibzfs *zfs,
                      const struct rlibzfs_trim_pool_args *args);

// Waits until a pool has written out what it holds in memory, as `zpool sync` does.
int rlibzfs_sync_pool(const struct rlibzfs *zfs, const char *pool);

// Waits until an activity has ended, as `zpool wait` does. `waited` gets whether there was one to wait for. An export
// of the pool ends the wait too, but a signal does not.
int rlibzfs_wait_for_activity(const struct rlibzfs *zfs,
                              const struct rlibzfs_wait_for_activity_args *args,
                              bool *waited);

// Reads the dedup table and the block reference table of a pool into the ARC, as `zpool prefetch` does.
int rlibzfs_prefetch_pool(const struct rlibzfs *zfs,
                          const char *pool);

// Removes unique entries from the dedup table of a pool, as `zpool ddtprune` does. Their blocks stay, but no new write
// is deduplicated against them.
int rlibzfs_prune_dedup_table(const struct rlibzfs *zfs,
                              const struct rlibzfs_prune_dedup_table_args *args);

// Enables every feature that the module supports and the `compatibility` property of the pool allows, as
// `zpool upgrade` does. `upgrade` gets what changed. When it fails part of the way, the features before that stay
// enabled.
int rlibzfs_upgrade_pool(const struct rlibzfs *zfs,
                         const struct rlibzfs_upgrade_pool_args *args,
                         struct rlibzfs_pool_upgrade **upgrade);

// Adds vdevs to a pool, as `zpool add` does. A RAID-Z or dRAID vdev cannot be removed again.
int rlibzfs_add_vdevs(const struct rlibzfs *zfs, const struct rlibzfs_add_vdevs_args *args);

// Attaches a device to a vdev, as `zpool attach` does. A device on its own becomes a mirror, and a mirror or RAID-Z
// grows by one device. Copying the data goes on after the call returns.
int rlibzfs_attach_vdev(const struct rlibzfs *zfs,
                        const struct rlibzfs_attach_vdev_args *args);

// Replaces a device, as `zpool replace` does. Copying the data goes on after the call returns, and the old device goes
// once it is done.
int rlibzfs_replace_vdev(const struct rlibzfs *zfs,
                         const struct rlibzfs_replace_vdev_args *args);

// Detaches a device from its mirror, or one that is being replaced or a hot spare in use from what holds it, as
// `zpool detach` does.
int rlibzfs_detach_vdev(const struct rlibzfs *zfs,
                        const char *pool,
                        const char *device);

// Removes a top-level vdev, a cache device or a hot spare that is not in use, as `zpool remove` does. The data of a
// top-level vdev is copied to the others first, which goes on after the call returns.
int rlibzfs_remove_vdev(const struct rlibzfs *zfs,
                        const char *pool,
                        const char *device);

// Stops the removal of a top-level vdev, which stays in the pool, as `zpool remove -s` does.
int rlibzfs_cancel_vdev_removal(const struct rlibzfs *zfs, const char *pool);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_POOL_H */
