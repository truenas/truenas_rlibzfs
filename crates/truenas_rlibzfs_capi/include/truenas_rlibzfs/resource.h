/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_RESOURCE_H
#define TRUENAS_RLIBZFS_RESOURCE_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"
#include "key.h"
#include "props.h"

// For `want` and `mask`: the user properties, whose names hold a colon.
#define RLIBZFS_RESOURCE_USER_PROPS 1

// For `want` and `mask`: the properties that the resource received from send streams, for one more ioctl.
#define RLIBZFS_RESOURCE_RECEIVED 2

// For `want` and `mask`: where a filesystem or snapshot is mounted, from the mount table.
#define RLIBZFS_RESOURCE_MOUNT_POINT 4

// Where the value of a property comes from once the one that is set is cleared.
enum rlibzfs_inherit_source {
    // From the parent, or the default for a property that is not inherited.
    RLIBZFS_INHERIT_SOURCE_PARENT = 0,
    // From the send stream that the resource was received from, if that has one, as `zfs inherit -S` takes it.
    RLIBZFS_INHERIT_SOURCE_RECEIVED = 1,
};

// How a mount keeps extended attributes.
enum rlibzfs_mount_xattr {
    // As the `xattr` property says.
    RLIBZFS_MOUNT_XATTR_UNSET = 0,
    // Not at all.
    RLIBZFS_MOUNT_XATTR_OFF = 1,
    // In the system attributes of each file.
    RLIBZFS_MOUNT_XATTR_SA = 2,
    // In a hidden directory of each file.
    RLIBZFS_MOUNT_XATTR_DIR = 3,
};

// The kind of object set in the kernel.
enum rlibzfs_objset_type {
    // Not told, as for a snapshot that is listed without any property.
    RLIBZFS_OBJSET_TYPE_NONE = 0,
    // A filesystem or a snapshot of one.
    RLIBZFS_OBJSET_TYPE_FILESYSTEM = 2,
    // A volume or a snapshot of one.
    RLIBZFS_OBJSET_TYPE_VOLUME = 3,
};

// Where a read takes the alternate root of a pool from, which `mountpoint` starts with.
enum rlibzfs_altroot {
    // From the handle, which asks the kernel again only after pools came or went. It does not notice a pool that
    // another program exported with `zpool export -F` and imported read-only again.
    RLIBZFS_ALTROOT_CACHED = 0,
    // From the kernel.
    RLIBZFS_ALTROOT_FRESH = 1,
    // From `known_altroot`, which is NULL for a pool without one.
    RLIBZFS_ALTROOT_KNOWN = 2,
};

// A figure of user accounting: what a user, group or project uses, or the most that it may use. It is in bytes, or
// for the `OBJ` figures in objects.
enum rlibzfs_user_quota_type {
    // What a user uses, `userused@`.
    RLIBZFS_USER_USED = 1,
    // A user's limit, `userquota@`.
    RLIBZFS_USER_QUOTA = 2,
    // What a group uses, `groupused@`.
    RLIBZFS_GROUP_USED = 3,
    // A group's limit, `groupquota@`.
    RLIBZFS_GROUP_QUOTA = 4,
    // What a user uses, `userobjused@`.
    RLIBZFS_USER_OBJ_USED = 5,
    // A user's limit, `userobjquota@`.
    RLIBZFS_USER_OBJ_QUOTA = 6,
    // What a group uses, `groupobjused@`.
    RLIBZFS_GROUP_OBJ_USED = 7,
    // A group's limit, `groupobjquota@`.
    RLIBZFS_GROUP_OBJ_QUOTA = 8,
    // What a project uses, `projectused@`.
    RLIBZFS_PROJECT_USED = 9,
    // A project's limit, `projectquota@`.
    RLIBZFS_PROJECT_QUOTA = 10,
    // What a project uses, `projectobjused@`.
    RLIBZFS_PROJECT_OBJ_USED = 11,
    // A project's limit, `projectobjquota@`.
    RLIBZFS_PROJECT_OBJ_QUOTA = 12,
};

// A listing of filesystems, volumes and snapshots.
struct rlibzfs_resources;

// A listing of what users, groups or projects use, or may use.
struct rlibzfs_user_spaces;

// What `rlibzfs_create_resource()` creates.
struct rlibzfs_create_resource_args {
    // The full name. It has to be given.
    const char *name;
    // `RLIBZFS_TYPE_FILESYSTEM` or `RLIBZFS_TYPE_VOLUME`. It has to be given.
    enum rlibzfs_type kind;
    // The size of a volume in bytes, a multiple of its `volblocksize`.
    uint64_t size;
    // The properties to set. A volume reserves no space unless its `refreservation` is set, which can be `auto` for
    // all that it can write.
    const struct rlibzfs_new_prop *props;
    // How many there are.
    size_t num_props;
    // The key that makes it an encryption root, or NULL for the encryption and the key of its parent, which has to be
    // loaded. Its `encryption` is `on` unless it is among `props`.
    const struct rlibzfs_new_encryption *encryption;
    // Creates the missing ancestors too, as filesystems. It is then no error when the resource exists already.
    bool parents;
    // Mounts a new filesystem, and each new ancestor, where its `mountpoint` says. One with `canmount` other than `on`
    // is not mounted.
    bool mount;
};

// What `rlibzfs_clone_snapshot()` creates.
struct rlibzfs_clone_snapshot_args {
    // The snapshot. It has to be given.
    const char *snapshot;
    // The full name of the clone, in the same pool. It has to be given.
    const char *target;
    // The properties to set, as for `rlibzfs_create_resource()`.
    const struct rlibzfs_new_prop *props;
    // How many there are.
    size_t num_props;
    // Creates the missing ancestors too, as filesystems. It is then no error when the clone exists already.
    bool parents;
    // Mounts a filesystem, and each new ancestor, as for `rlibzfs_create_resource()`.
    bool mount;
};

// What `rlibzfs_set_resource_properties()` sets.
struct rlibzfs_set_resource_properties_args {
    // The filesystem, volume or snapshot. It has to be given.
    const char *resource;
    // The properties to set. A property that is given twice takes its last value.
    const struct rlibzfs_new_prop *props;
    // How many there are.
    size_t num_props;
    // Leaves the mounts where they are when `mountpoint` changes or `canmount` turns `off`, until the filesystem is
    // next mounted.
    bool no_remount;
};

// What `rlibzfs_inherit_resource_property()` clears.
struct rlibzfs_inherit_resource_property_args {
    // The filesystem, volume or snapshot. It has to be given.
    const char *resource;
    // The name of the property. It has to be given.
    const char *property;
    // Where the value then comes from.
    enum rlibzfs_inherit_source source;
};

// What `rlibzfs_rename_resource()` renames.
struct rlibzfs_rename_resource_args {
    // The filesystem or volume. It has to be given.
    const char *resource;
    // Its new full name, in the same pool. It has to be given.
    const char *to;
    // Creates the missing ancestors of the new name, as filesystems.
    bool parents;
    // Leaves each mount where it is.
    bool no_unmount;
    // Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted.
    bool force_unmount;
};

// What `rlibzfs_destroy_resource()` destroys.
struct rlibzfs_destroy_resource_args {
    // The filesystem or volume. It has to be given.
    const char *resource;
    // Destroys everything beneath it and all of the snapshots too, which needs root.
    bool recursive;
    // Destroys the clones of the snapshots too, wherever they are, with everything beneath them. It implies
    // `recursive`.
    bool clones;
    // Releases the holds of the snapshots first.
    bool release_holds;
    // Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted.
    bool force_unmount;
    // Marks a snapshot that has holds or clones left, so that it is destroyed once the last of them goes, rather than
    // failing for it. What it is a snapshot of stays until then.
    bool defer;
};

// What takes the place of the properties of a filesystem for one mount. The properties then have the source
// `RLIBZFS_SOURCE_TEMPORARY`. An option that is unset leaves its property as it is.
struct rlibzfs_mount_options {
    // Whether reads update access times.
    enum rlibzfs_tristate atime;
    // Whether they do so only now and then, which counts only while `atime` is on.
    enum rlibzfs_tristate relatime;
    // Whether device nodes can be opened.
    enum rlibzfs_tristate devices;
    // Whether programs can be run.
    enum rlibzfs_tristate exec;
    // Whether the mount is read-only. That of a pool that is imported read-only always is.
    enum rlibzfs_tristate readonly;
    // Whether the set-user-ID and set-group-ID bits count.
    enum rlibzfs_tristate setuid;
    // How extended attributes are kept.
    enum rlibzfs_mount_xattr xattr;
};

// What `rlibzfs_mount_resource()` mounts.
struct rlibzfs_mount_resource_args {
    // The filesystem or snapshot. It has to be given.
    const char *resource;
    // Where to mount it, or NULL for its `mountpoint`, which a snapshot does not have.
    const char *mount_point;
    // What takes the place of its properties.
    struct rlibzfs_mount_options options;
    // Mounts a filesystem with `canmount=off`, or a redacted one, too.
    bool force;
    // Loads the key of an encrypted filesystem from its `keylocation` when it is not loaded.
    bool load_key;
    // Mounts the filesystems beneath it too, each that `zfs mount -a` would mount.
    bool recursive;
};

// What `rlibzfs_unmount_resource()` unmounts.
struct rlibzfs_unmount_resource_args {
    // The filesystem or snapshot. It has to be given.
    const char *resource;
    // The mount point of the one mount to unmount, or NULL for each mount of the resource.
    const char *mount_point;
    // Unmounts the filesystems beneath it too, but for those with `mountpoint=legacy`.
    bool recursive;
    // Unmounts with `MNT_FORCE`. ZFS on Linux ignores it, so what is busy stays mounted.
    bool force;
    // Detaches what is busy, which is then unmounted once it no longer is.
    bool lazy;
    // Unloads the key of each encryption root among them afterwards.
    bool unload_key;
};

// What the kernel tells of a resource without reading any property.
struct rlibzfs_objset_stats {
    // The GUID.
    uint64_t guid;
    // The transaction group that the resource was created in.
    uint64_t creation_txg;
    // The kind of object set.
    enum rlibzfs_objset_type objset_type;
    // Whether the resource is a snapshot.
    bool is_snapshot;
    // Whether the resource is being received.
    bool inconsistent;
    // Whether the resource was received from a redacted stream.
    bool redacted;
    // How many clones a snapshot has.
    uint64_t num_clones;
    // The snapshot that a clone was created from, or NULL.
    const char *origin;
    // Whether the resource is encrypted, which only the ZFS of TrueNAS tells.
    enum rlibzfs_tristate encrypted;
};

// How a resource is encrypted.
struct rlibzfs_encryption_info {
    // The encryption root, whose key wraps the resource's keys.
    const char *encryption_root;
    // Whether the resource is its own encryption root.
    bool is_root;
    // The `keylocation` of an encryption root, or NULL for any other resource.
    const char *key_location;
    // Whether the key is loaded.
    bool key_loaded;
};

// A filesystem, volume or snapshot.
struct rlibzfs_resource {
    // The full name.
    const char *name;
    // The type.
    enum rlibzfs_type kind;
    // The name of its pool.
    const char *pool_name;
    // What the kernel tells without reading any property.
    struct rlibzfs_objset_stats stats;
    // The parts of `want` that came, as `RLIBZFS_RESOURCE_*` added up. The resource does not have the others.
    uint32_t mask;
    // The properties that were asked for and that it has.
    struct rlibzfs_props props;
    // The properties that it received from send streams, or NULL unless `RLIBZFS_RESOURCE_RECEIVED` is in `mask`.
    const struct rlibzfs_props *received;
    // Where it is mounted, or NULL when it is not, or unless `RLIBZFS_RESOURCE_MOUNT_POINT` is in `mask`.
    const char *mount_point;
    // How it is encrypted, or NULL when it is not, or unless the properties of `RLIBZFS_SET_ENCRYPTION` were asked
    // for.
    const struct rlibzfs_encryption_info *encryption;
};

// What `rlibzfs_resource()` reads.
struct rlibzfs_resource_args {
    // The filesystem, volume, snapshot or pool. It has to be given.
    const char *name;
    // The names of the properties to read. `type`, `guid`, `createtxg` and `origin` cost nothing. Any other makes the
    // kernel build the resource's whole list of properties.
    const char *const *props;
    // How many there are.
    size_t num_props;
    // Reads every property, whatever `props` names, which also takes one more ioctl, the mount table and the pool's
    // alternate root.
    bool all_props;
    // What else to read, as `RLIBZFS_RESOURCE_*` added up.
    uint32_t want;
    // Where the pool's alternate root comes from.
    enum rlibzfs_altroot altroot;
    // The pool's alternate root for `RLIBZFS_ALTROOT_KNOWN`.
    const char *known_altroot;
};

// What `rlibzfs_walk_resources()` lists.
struct rlibzfs_walk_resources_args {
    // The resource or pool to start at, which comes first. It has to be given.
    const char *root;
    // The names of the properties to read of each, as for `rlibzfs_resource()`.
    const char *const *props;
    // How many there are.
    size_t num_props;
    // Reads every property, whatever `props` names.
    bool all_props;
    // What else to read of each, as `RLIBZFS_RESOURCE_*` added up.
    uint32_t want;
    // Where the pool's alternate root comes from.
    enum rlibzfs_altroot altroot;
    // The pool's alternate root for `RLIBZFS_ALTROOT_KNOWN`.
    const char *known_altroot;
    // Lists the snapshots too, each filesystem's and volume's before its children.
    bool snapshots;
};

// What `rlibzfs_child_resources()` lists.
struct rlibzfs_child_resources_args {
    // The resource or pool whose children are listed. It has to be given.
    const char *parent;
    // The names of the properties to read of each, as for `rlibzfs_resource()`.
    const char *const *props;
    // How many there are.
    size_t num_props;
    // Reads every property, whatever `props` names.
    bool all_props;
    // What else to read of each, as `RLIBZFS_RESOURCE_*` added up.
    uint32_t want;
    // Where the pool's alternate root comes from.
    enum rlibzfs_altroot altroot;
    // The pool's alternate root for `RLIBZFS_ALTROOT_KNOWN`.
    const char *known_altroot;
};

// What `rlibzfs_root_filesystems()` reads of each pool's root filesystem.
struct rlibzfs_root_filesystems_args {
    // The names of the properties to read of each, as for `rlibzfs_resource()`.
    const char *const *props;
    // How many there are.
    size_t num_props;
    // Reads every property, whatever `props` names.
    bool all_props;
    // What else to read of each, as `RLIBZFS_RESOURCE_*` added up.
    uint32_t want;
};

// What `rlibzfs_user_space()` lists.
struct rlibzfs_user_space_args {
    // The filesystem or snapshot. It has to be given.
    const char *resource;
    // The figure. It has to be given.
    enum rlibzfs_user_quota_type quota_type;
};

// The figure of one user, group or project.
struct rlibzfs_user_space {
    // The ID of the user, group or project.
    uint32_t xid;
    // The bytes or objects.
    uint64_t value;
};

// What `rlibzfs_user_quota()` reads.
struct rlibzfs_user_quota_args {
    // The filesystem or snapshot. It has to be given.
    const char *resource;
    // The figure. It has to be given.
    enum rlibzfs_user_quota_type quota_type;
    // The ID of the user, group or project.
    uint32_t xid;
};

// A limit for one user, group or project.
struct rlibzfs_user_quota {
    // The figure, which has to be a limit.
    enum rlibzfs_user_quota_type quota_type;
    // The ID of the user, group or project.
    uint32_t xid;
    // The most bytes or objects, or 0 for no limit.
    uint64_t value;
};

// What `rlibzfs_set_user_quotas()` sets.
struct rlibzfs_set_user_quotas_args {
    // The filesystem. It has to be given.
    const char *resource;
    // The limits. The last one of a figure for an ID counts.
    const struct rlibzfs_user_quota *quotas;
    // How many there are.
    size_t num_quotas;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// Creates a filesystem or volume, as `zfs create` does. Nothing is shared. A new volume is busy until udev has made
// its device node.
int rlibzfs_create_resource(const struct rlibzfs *zfs,
                            const struct rlibzfs_create_resource_args *args);

// Creates a filesystem or volume from a snapshot, as `zfs clone` does. It shares the encryption root of the snapshot.
int rlibzfs_clone_snapshot(const struct rlibzfs *zfs,
                           const struct rlibzfs_clone_snapshot_args *args);

// Promotes a clone, as `zfs promote` does. It takes over the snapshots of its origin up to the one that it was created
// from, and the origin becomes its clone.
int rlibzfs_promote_clone(const struct rlibzfs *zfs,
                          const char *clone);

// Sets properties of a filesystem, volume or snapshot, as `zfs set` does. The kernel sets each on its own, so when
// `failures` lists some that it could not set, the others are set. The mounts of the filesystem follow, but nothing is
// shared again.
int rlibzfs_set_resource_properties(const struct rlibzfs *zfs,
                                    const struct rlibzfs_set_resource_properties_args *args);

// Clears a property that is set on a filesystem, volume or snapshot, as `zfs inherit` does. The mounts of the
// filesystem follow.
int rlibzfs_inherit_resource_property(const struct rlibzfs *zfs,
                                      const struct rlibzfs_inherit_resource_property_args *args);

// Renames a filesystem or volume with everything beneath it, as `zfs rename` does. What is mounted is unmounted first,
// and mounted again where it then belongs.
int rlibzfs_rename_resource(const struct rlibzfs *zfs,
                            const struct rlibzfs_rename_resource_args *args);

// Destroys a filesystem or volume, as `zfs destroy` does. A recursive destroy goes on past what it cannot destroy, and
// then fails with `RLIBZFS_E_RESOURCE_NOT_DESTROYED` and what is left in `failures`.
int rlibzfs_destroy_resource(const struct rlibzfs *zfs,
                             const struct rlibzfs_destroy_resource_args *args);

// Mounts a filesystem or snapshot, as `zfs mount` does. What is mounted already is left as it is. `mounted` gets the
// names of what it mounted, in that order. When it fails, what it mounted before stays mounted.
int rlibzfs_mount_resource(const struct rlibzfs *zfs,
                           const struct rlibzfs_mount_resource_args *args,
                           struct rlibzfs_names **mounted);

// Unmounts a filesystem or snapshot in the mount namespace of the caller, as `zfs unmount` does. What is not mounted
// is left as it is. `unmounted` gets the names of what it unmounted, in that order. When it fails, what it unmounted
// before stays unmounted, unless what failed was unloading a key.
int rlibzfs_unmount_resource(const struct rlibzfs *zfs,
                             const struct rlibzfs_unmount_resource_args *args,
                             struct rlibzfs_names **unmounted);

// Reads one filesystem, volume or snapshot. A pool's name reads its root filesystem.
struct rlibzfs_resource *rlibzfs_resource(const struct rlibzfs *zfs,
                                          const struct rlibzfs_resource_args *args);

// Whether a filesystem, volume or snapshot has the name.
int rlibzfs_resource_exists(const struct rlibzfs *zfs, const char *name, bool *exists);

// Lists a resource and everything beneath it. After an item that failed it goes on with the rest.
struct rlibzfs_resources *rlibzfs_walk_resources(const struct rlibzfs *zfs,
                                                 const struct rlibzfs_walk_resources_args *args);

// Lists the filesystems and volumes directly beneath a resource, in no order. It ends after an item that failed.
struct rlibzfs_resources *rlibzfs_child_resources(const struct rlibzfs *zfs,
                                                  const struct rlibzfs_child_resources_args *args);

// Lists the root filesystem of each imported pool. After an item that failed it goes on with the rest.
struct rlibzfs_resources *rlibzfs_root_filesystems(const struct rlibzfs *zfs,
                                                   const struct rlibzfs_root_filesystems_args *args);

// The next resource, which lasts until the next read or the close.
const struct rlibzfs_resource *rlibzfs_resources_read(struct rlibzfs_resources *list);

// Ends a listing. NULL is ignored.
void rlibzfs_resources_close(struct rlibzfs_resources *list);

// What the property names of a figure start with, such as `userquota@`, which an ID follows, or NULL for a figure that
// is not listed. It is not freed.
const char *rlibzfs_user_quota_prefix(enum rlibzfs_user_quota_type quota_type);

// Lists one figure of every user, group or project that has it. A figure that needs a feature that the pool lacks has
// none. It ends after an item that failed.
struct rlibzfs_user_spaces *rlibzfs_user_space(const struct rlibzfs *zfs,
                                               const struct rlibzfs_user_space_args *args);

// The next figure, which lasts until the next read or the close.
const struct rlibzfs_user_space *rlibzfs_user_spaces_read(struct rlibzfs_user_spaces *list);

// The next figures as an array, and in `count` how many they are, which takes far fewer calls than reading them one by
// one. They last until the next read or the close. When reading fails after some figures, it returns those, and the
// next read fails.
const struct rlibzfs_user_space *rlibzfs_user_spaces_read_many(struct rlibzfs_user_spaces *list,
                                                               size_t *count);

// Ends a listing. NULL is ignored.
void rlibzfs_user_spaces_close(struct rlibzfs_user_spaces *list);

// Reads one figure of one user, group or project, which is 0 for a limit that is not set. Users need no permission to
// read their own figures and those of their groups. A figure that needs a feature that the pool lacks fails with
// `ENOTSUP`.
int rlibzfs_user_quota(const struct rlibzfs *zfs,
                       const struct rlibzfs_user_quota_args *args,
                       uint64_t *value);

// Sets what users, groups or projects may use of a filesystem. The kernel sets each limit on its own, so when
// `failures` lists some that it could not set, by a name such as `userquota@1000`, the others are set.
int rlibzfs_set_user_quotas(const struct rlibzfs *zfs,
                            const struct rlibzfs_set_user_quotas_args *args);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_RESOURCE_H */
