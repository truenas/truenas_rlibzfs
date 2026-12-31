/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_EVENTS_H
#define TRUENAS_RLIBZFS_EVENTS_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"
#include "vdev.h"

// For `rlibzfs_events_seek()`: before the oldest event that the kernel keeps.
#define RLIBZFS_EVENTS_START 0

// For `rlibzfs_events_seek()`: after the newest event.
#define RLIBZFS_EVENTS_END UINT64_MAX

// A listing of the kernel's events.
struct rlibzfs_events;

// A listing of a pool's history.
struct rlibzfs_history;

// A record of a pool's history: a command of the ZFS tools, or an internal record, which is a change that the kernel
// made or a logged ioctl.
struct rlibzfs_history_record {
    // When, in seconds since the epoch.
    uint64_t time;
    // The command line of a command, or NULL.
    const char *command;
    // The user ID of the caller.
    uint64_t who;
    // The host's name, or NULL.
    const char *host;
    // The zone's name, or NULL.
    const char *zone;
    // The transaction group of a change.
    uint64_t txg;
    // The number of a change that a release before feature flags logged.
    uint64_t internal_event;
    // What a change did, or NULL.
    const char *internal_str;
    // The name of a change, or NULL.
    const char *internal_name;
    // The resource that a change was made to, or NULL.
    const char *resource;
    // That resource's object number.
    uint64_t resource_id;
    // The name of a logged ioctl, or NULL.
    const char *ioctl;
    // The arguments of a logged ioctl.
    struct rlibzfs_nvlist input;
    // What a logged ioctl returned.
    struct rlibzfs_nvlist output;
    // The packed size of what a logged ioctl returned when it was too large to log.
    uint64_t output_size;
    // The error number of a logged ioctl that failed.
    uint64_t errnum;
    // How long a logged ioctl took, in nanoseconds.
    uint64_t elapsed_ns;
    // The pairs that have no field here, if there are any.
    struct rlibzfs_nvlist other;
};

// An event that the kernel posted: a fault report, whose class starts with `ereport.`, or a notice that something
// changed, whose class starts with `sysevent.` or `resource.`.
struct rlibzfs_event {
    // The event's number, which counts up from 1 since the module was loaded.
    uint64_t eid;
    // The class, such as `sysevent.fs.zfs.history_event` or `ereport.fs.zfs.checksum`.
    const char *event_class;
    // When the kernel posted it, in seconds since the epoch.
    int64_t time_sec;
    // The nanoseconds that come on top of `time_sec`.
    int64_t time_nsec;
    // How many events the listing missed just before this one, because the kernel dropped or did not post them.
    uint64_t dropped;
    // The pool that it is about, or NULL.
    const char *pool;
    // The pool's GUID.
    uint64_t pool_guid;
    // The GUID of the vdev that it is about.
    uint64_t vdev_guid;
    // The path of that vdev, or NULL.
    const char *vdev_path;
    // The state that the vdev was in, or 0 for an event that does not say.
    enum rlibzfs_vdev_state vdev_state;
    // The internal record of the pool's history that a `sysevent.fs.zfs.history_event` is about, and otherwise NULL.
    const struct rlibzfs_history_record *history;
    // Every pair of the event.
    struct rlibzfs_nvlist list;
};

// What `rlibzfs_pool_history()` lists.
struct rlibzfs_pool_history_args {
    // The pool. It has to be given.
    const char *pool;
    // Where to start: 0, or what `rlibzfs_history_offset()` returned.
    uint64_t offset;
    // Lists the internal records too.
    bool include_internal;
};

// An object of which a pool could not read a block.
struct rlibzfs_error_entry {
    // The objset number of the resource, or 0 for the pool's own metadata.
    uint64_t objset;
    // The object's number within it.
    uint64_t object;
};

// The objects in a pool's error log.
struct rlibzfs_error_entries {
    // The objects.
    const struct rlibzfs_error_entry *items;
    // How many there are.
    size_t count;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// Lists the kernel's events, from the oldest that it keeps. After an item that failed with `EINTR` it goes on, and
// after any other it ends.
struct rlibzfs_events *rlibzfs_events(const struct rlibzfs *zfs);

// The next event, which lasts until the next read or the close. At the newest event the listing ends, or waits for
// the next one when it blocks.
const struct rlibzfs_event *rlibzfs_events_read(struct rlibzfs_events *list);

// Makes `rlibzfs_events_read()` wait for the next event rather than end at the newest, or the other way round. A
// signal ends the wait with `EINTR`.
int rlibzfs_events_set_blocking(struct rlibzfs_events *list,
                                bool blocking);

// Goes on after the event with the number, or from `RLIBZFS_EVENTS_START` or `RLIBZFS_EVENTS_END`. It fails with
// `ENOENT` for an event that the kernel does not keep.
int rlibzfs_events_seek(struct rlibzfs_events *list,
                        uint64_t eid);

// Ends a listing. NULL is ignored.
void rlibzfs_events_close(struct rlibzfs_events *list);

// Lists the history of a pool, oldest first. A pool keeps the records of its creation and the latest. It ends after an
// item that failed.
struct rlibzfs_history *rlibzfs_pool_history(const struct rlibzfs *zfs,
                                             const struct rlibzfs_pool_history_args *args);

// The next record, which lasts until the next read or the close.
const struct rlibzfs_history_record *rlibzfs_history_read(struct rlibzfs_history *list);

// Where the record that comes next starts, for the `offset` of a later listing.
int rlibzfs_history_offset(struct rlibzfs_history *list, uint64_t *offset);

// Ends a listing. NULL is ignored.
void rlibzfs_history_close(struct rlibzfs_history *list);

// The objects in a pool's error log, each once and in order.
struct rlibzfs_error_entries *rlibzfs_error_log(const struct rlibzfs *zfs, const char *pool);

// The name that `zpool status -v` shows for an object in a pool's error log: the file's path when its filesystem is
// mounted, and otherwise the resource's name with the path or the numbers.
char *rlibzfs_error_entry_path(const struct rlibzfs *zfs,
                               const char *pool,
                               const struct rlibzfs_error_entry *entry);

// The name of the resource of a pool that has the objset number.
char *rlibzfs_resource_name_by_id(const struct rlibzfs *zfs, const char *pool, uint64_t objset);

// The path of a file from the root of its filesystem, by its object number.
char *rlibzfs_object_path(const struct rlibzfs *zfs, const char *resource, uint64_t object);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_EVENTS_H */
