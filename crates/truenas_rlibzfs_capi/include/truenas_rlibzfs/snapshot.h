/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_SNAPSHOT_H
#define TRUENAS_RLIBZFS_SNAPSHOT_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"
#include "props.h"
#include "resource.h"

// The order that `rlibzfs_snapshots()` lists snapshots in.
enum rlibzfs_snapshot_order {
    // The kernel's, which does not follow the names or when the snapshots were made. Each comes as soon as it is
    // read.
    RLIBZFS_SNAPSHOT_ORDER_UNSORTED = 0,
    // Oldest first. The whole list is read before the first one comes.
    RLIBZFS_SNAPSHOT_ORDER_CREATE_TXG = 1,
};

// How the snapshots of a call are picked.
enum rlibzfs_snapshot_select {
    // Each by its full name, in `names`.
    RLIBZFS_SNAPSHOT_SELECT_NAMED = 0,
    // Those with the one `name` of `resource` and of each filesystem and volume beneath it, as `zfs snapshot -r` and
    // `zfs destroy -r` pick them.
    RLIBZFS_SNAPSHOT_SELECT_TREE = 1,
    // Every snapshot that `resource` has.
    RLIBZFS_SNAPSHOT_SELECT_ALL = 2,
};

// What `rlibzfs_snapshots()` lists.
struct rlibzfs_snapshots_args {
    // The filesystem or volume whose snapshots are listed. It has to be given.
    const char *resource;
    // The names of the properties to read of each, as for `rlibzfs_resource()`.
    const char *const *props;
    // How many there are.
    size_t num_props;
    // Reads every property, whatever `props` names.
    bool all_props;
    // What else to read of each, as `RLIBZFS_RESOURCE_*` added up.
    uint32_t want;
    // The first transaction group whose snapshots are listed, or 0.
    uint64_t min_txg;
    // The last transaction group whose snapshots are listed, or 0 for no last one.
    uint64_t max_txg;
    // The order.
    enum rlibzfs_snapshot_order order;
};

// What a filesystem's or volume's snapshot was, kept after the snapshot's data is gone, so that an incremental send
// can start from it.
struct rlibzfs_bookmark {
    // The full name, `RESOURCE#BOOKMARK`.
    const char *name;
    // The GUID of the snapshot.
    uint64_t guid;
    // The transaction group that the snapshot was created in.
    uint64_t createtxg;
    // When the snapshot was created, in seconds since the epoch.
    uint64_t creation;
    // The GUID of the snapshot's IV set, or 0 when it is not encrypted.
    uint64_t ivset_guid;
    // The space that the snapshot referenced, or `RLIBZFS_NONE` when the bookmark does not record it.
    uint64_t referenced;
    // The logical space that the snapshot referenced, or `RLIBZFS_NONE`.
    uint64_t logical_referenced;
    // The compression ratio of the snapshot in hundredths, or `RLIBZFS_NONE`.
    uint64_t compress_ratio;
    // The GUIDs of the snapshots that a redaction bookmark redacts with, or NULL for any other bookmark. Only
    // `rlibzfs_bookmarks()` reads them.
    const uint64_t *redact_snaps;
    // How many there are.
    size_t num_redact_snaps;
    // Whether the redaction of a redaction bookmark finished. Only `rlibzfs_bookmarks()` reads it.
    enum rlibzfs_tristate redact_complete;
};

// Bookmarks.
struct rlibzfs_bookmarks {
    // The bookmarks.
    const struct rlibzfs_bookmark *items;
    // How many there are.
    size_t count;
};

// A hold, which keeps a snapshot from being destroyed.
struct rlibzfs_hold {
    // The tag.
    const char *tag;
    // When it was placed, in seconds since the epoch.
    uint64_t time;
};

// The holds of a snapshot.
struct rlibzfs_holds {
    // The holds, in the order of their tags.
    const struct rlibzfs_hold *items;
    // How many there are.
    size_t count;
};

// Space, in bytes.
struct rlibzfs_space {
    // The space allocated, as `used` and `written` count it.
    uint64_t used;
    // The size of the data after compression.
    uint64_t compressed;
    // The size of the data before compression.
    uint64_t uncompressed;
};

// The snapshots that a call acts on. A field that belongs to another choice of `select` has to be zero.
struct rlibzfs_snapshot_selection {
    // How they are picked.
    enum rlibzfs_snapshot_select select;
    // For `RLIBZFS_SNAPSHOT_SELECT_NAMED`, their full names, all in one pool.
    const char *const *names;
    // How many there are.
    size_t num_names;
    // For the other two, the filesystem or volume. It then has to be given.
    const char *resource;
    // For `RLIBZFS_SNAPSHOT_SELECT_TREE`, what follows the `@` in the name of each. It then has to be given.
    const char *name;
    // For `RLIBZFS_SNAPSHOT_SELECT_TREE`, filesystems and volumes to leave out with everything beneath them.
    const char *const *exclude;
    // How many there are.
    size_t num_exclude;
    // For `RLIBZFS_SNAPSHOT_SELECT_ALL`, adds the snapshots of everything beneath `resource`.
    bool recursive;
};

// What `rlibzfs_create_snapshots()` takes.
struct rlibzfs_create_snapshots_args {
    // The new snapshots, named or in a tree.
    struct rlibzfs_snapshot_selection snapshots;
    // User properties to set on each, with their values in `text`.
    const struct rlibzfs_new_prop *user_props;
    // How many there are.
    size_t num_user_props;
};

// What `rlibzfs_destroy_snapshots()` destroys.
struct rlibzfs_destroy_snapshots_args {
    // The snapshots.
    struct rlibzfs_snapshot_selection snapshots;
    // Marks a snapshot that has holds or clones, so that it is destroyed once the last of them goes, rather than
    // failing for it.
    bool defer;
    // Releases their holds first. The holds stay released when the destroy then fails.
    bool release_holds;
    // Destroys their clones first, wherever they are, with everything beneath them, which needs root.
    bool clones;
    // Unmounts the snapshots and clones first, wherever they are mounted. Without it a mounted clone fails the whole
    // call with `RLIBZFS_E_RESOURCE_MOUNTED`, and a snapshot fails with `EBUSY` while it is mounted anywhere but in
    // `.zfs/snapshot`.
    bool unmount;
    // Destroys each on its own, which needs root, so that those that cannot be destroyed do not keep the others.
    bool independently;
};

// What `rlibzfs_hold_snapshots()` and `rlibzfs_hold_snapshots_temporarily()` hold.
struct rlibzfs_hold_snapshots_args {
    // The snapshots.
    struct rlibzfs_snapshot_selection snapshots;
    // The tag of each hold, which a snapshot can have once. It is shorter than 256 bytes, and that of a temporary hold
    // shorter than 239. It has to be given.
    const char *tag;
};

// Holds that `rlibzfs_free()` releases, as the end of the program does.
struct rlibzfs_temporary_holds {
    // The names of the snapshots that are not held because they do not exist.
    const char *const *skipped;
    // How many there are.
    size_t num_skipped;
};

// What `rlibzfs_release_holds()` releases.
struct rlibzfs_release_holds_args {
    // The snapshots.
    struct rlibzfs_snapshot_selection snapshots;
    // The tag of the holds, or NULL for every hold that they have.
    const char *tag;
};

// What `rlibzfs_rename_snapshot()` renames.
struct rlibzfs_rename_snapshot_args {
    // The snapshot. It has to be given.
    const char *snapshot;
    // Its new full name, of the same filesystem or volume. It has to be given.
    const char *to;
    // Renames the snapshot of the same name of everything beneath the filesystem or volume too.
    bool recursive;
    // Leaves the snapshot mounted beneath `.zfs/snapshot`.
    bool no_unmount;
};

// What `rlibzfs_rollback_resource()` rolls back.
struct rlibzfs_rollback_resource_args {
    // The snapshot to roll its filesystem or volume back to. It has to be given.
    const char *snapshot;
    // Destroys the snapshots and bookmarks that are newer than it first. They stay destroyed when the rollback then
    // fails.
    bool destroy_newer;
    // Destroys the clones of the newer snapshots too, with everything beneath them, which needs root. It implies
    // `destroy_newer`.
    bool destroy_clones;
    // Unmounts the snapshots and clones that it destroys first, wherever they are mounted. Without it a mounted clone
    // fails the call with `RLIBZFS_E_RESOURCE_MOUNTED`, and a newer snapshot fails it with `EBUSY` while it is mounted
    // anywhere but in `.zfs/snapshot`.
    bool unmount;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// Lists the snapshots of a filesystem or volume, but not those beneath it. It ends after an item that failed.
struct rlibzfs_resources *rlibzfs_snapshots(const struct rlibzfs *zfs,
                                            const struct rlibzfs_snapshots_args *args);

// The bookmarks of a filesystem or volume, oldest first.
struct rlibzfs_bookmarks *rlibzfs_bookmarks(const struct rlibzfs *zfs, const char *resource);

// One bookmark, by its full name.
struct rlibzfs_bookmark *rlibzfs_bookmark(const struct rlibzfs *zfs, const char *name);

// The holds of a snapshot.
struct rlibzfs_holds *rlibzfs_snapshot_holds(const struct rlibzfs *zfs, const char *snapshot);

// The space written to a filesystem, volume or snapshot since an older snapshot or a bookmark of it.
int rlibzfs_space_written_since(const struct rlibzfs *zfs,
                                const char *resource,
                                const char *since,
                                struct rlibzfs_space *space);

// The space that destroying the snapshots from the first to the last of one filesystem or volume would free.
int rlibzfs_space_freed_by_destroying(const struct rlibzfs *zfs,
                                      const char *first,
                                      const char *last,
                                      struct rlibzfs_space *space);

// Takes snapshots, all of them or none, in one transaction group. `created` gets their full names.
int rlibzfs_create_snapshots(const struct rlibzfs *zfs,
                             const struct rlibzfs_create_snapshots_args *args,
                             struct rlibzfs_names **created);

// Destroys snapshots, all of them or none unless `independently` is set. One that does not exist is skipped.
int rlibzfs_destroy_snapshots(const struct rlibzfs *zfs,
                              const struct rlibzfs_destroy_snapshots_args *args);

// Holds snapshots, all of them or none, so that they cannot be destroyed until the holds are released. One that does
// not exist is skipped, and `skipped` gets its name.
int rlibzfs_hold_snapshots(const struct rlibzfs *zfs,
                           const struct rlibzfs_hold_snapshots_args *args,
                           struct rlibzfs_names **skipped);

// Holds snapshots until the program frees the result or ends, all of them or none. It logs nothing.
struct rlibzfs_temporary_holds *rlibzfs_hold_snapshots_temporarily(const struct rlibzfs *zfs,
                                                                   const struct rlibzfs_hold_snapshots_args *args);

// Releases holds, all of them or none. It fails when a snapshot that is named does not have the tag, while in a tree
// or among all snapshots one without it is skipped. A snapshot whose destroy was deferred goes with its last hold.
int rlibzfs_release_holds(const struct rlibzfs *zfs,
                          const struct rlibzfs_release_holds_args *args);

// Renames a snapshot, as `zfs rename` does.
int rlibzfs_rename_snapshot(const struct rlibzfs *zfs,
                            const struct rlibzfs_rename_snapshot_args *args);

// Rolls a filesystem or volume back to a snapshot, as `zfs rollback` does. It fails with `EEXIST` when there are newer
// snapshots or bookmarks, unless they are to be destroyed.
int rlibzfs_rollback_resource(const struct rlibzfs *zfs,
                              const struct rlibzfs_rollback_resource_args *args);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_SNAPSHOT_H */
