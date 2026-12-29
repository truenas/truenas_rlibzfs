/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_BASE_H
#define TRUENAS_RLIBZFS_BASE_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// The version of the library's ABI, which its file name ends with. It rises with a change that a program built with an
// older header would not survive.
#define RLIBZFS_ABI_VERSION 1

// A number that is absent.
#define RLIBZFS_NONE UINT64_MAX

// A module without the feature can import a pool in which it is active, read-only.
#define RLIBZFS_FEATURE_READONLY_COMPAT 1

// The feature is needed to read the pool's meta object set.
#define RLIBZFS_FEATURE_MOS 2

// Enabling the feature activates it.
#define RLIBZFS_FEATURE_ACTIVATE_ON_ENABLE 4

// The resources that use the feature are what activate it.
#define RLIBZFS_FEATURE_PER_DATASET 8

// An upgrade of a pool does not enable the feature.
#define RLIBZFS_FEATURE_NO_UPGRADE 16

// How the value of a property is typed.
enum rlibzfs_property_type {
    // A number.
    RLIBZFS_PROPERTY_TYPE_NUMBER = 1,
    // Text.
    RLIBZFS_PROPERTY_TYPE_STRING = 2,
    // One of a fixed set of names, each of which stands for a number.
    RLIBZFS_PROPERTY_TYPE_INDEX = 3,
};

// The objects that properties belong to.
enum rlibzfs_property_class {
    // Filesystems, volumes and snapshots.
    RLIBZFS_PROPERTY_CLASS_RESOURCE = 1,
    // Pools.
    RLIBZFS_PROPERTY_CLASS_POOL = 2,
    // Vdevs.
    RLIBZFS_PROPERTY_CLASS_VDEV = 3,
};

// When a property can be set.
enum rlibzfs_property_attr {
    // At any time, and children do not inherit it.
    RLIBZFS_PROPERTY_ATTR_DEFAULT = 1,
    // Never.
    RLIBZFS_PROPERTY_ATTR_READONLY = 2,
    // At any time, and children inherit it.
    RLIBZFS_PROPERTY_ATTR_INHERIT = 3,
    // At creation only. It is inherited when it is not set.
    RLIBZFS_PROPERTY_ATTR_ONETIME = 4,
    // At creation only. It takes its default when it is not set.
    RLIBZFS_PROPERTY_ATTR_ONETIME_DEFAULT = 5,
};

// The properties of a named set, which a read can take as they are. They cost what their properties cost, so ask for
// the narrowest one that holds what the program reads.
enum rlibzfs_property_set {
    // The properties of a filesystem.
    RLIBZFS_SET_FILESYSTEM = 1,
    // The read-only properties of a filesystem.
    RLIBZFS_SET_FILESYSTEM_READONLY = 2,
    // The properties that a snapshot of a filesystem has too.
    RLIBZFS_SET_FILESYSTEM_SNAPSHOT = 3,
    // The read-only properties that a snapshot of a filesystem has too.
    RLIBZFS_SET_FILESYSTEM_SNAPSHOT_READONLY = 4,
    // The properties of a volume.
    RLIBZFS_SET_VOLUME = 5,
    // The read-only properties of a volume.
    RLIBZFS_SET_VOLUME_READONLY = 6,
    // The properties that a snapshot of a volume has too.
    RLIBZFS_SET_VOLUME_SNAPSHOT = 7,
    // The read-only properties that a snapshot of a volume has too.
    RLIBZFS_SET_VOLUME_SNAPSHOT_READONLY = 8,
    // The space that a resource uses and has.
    RLIBZFS_SET_SPACE = 9,
    // The properties that `encryption` of a resource is made of.
    RLIBZFS_SET_ENCRYPTION = 10,
    // The properties of a pool that can be set.
    RLIBZFS_SET_POOL = 20,
    // The read-only properties of a pool.
    RLIBZFS_SET_POOL_READONLY = 21,
    // The space of each allocation class of a pool.
    RLIBZFS_SET_POOL_CLASS_SPACE = 22,
    // The space of a pool, with that of each allocation class.
    RLIBZFS_SET_POOL_SPACE = 23,
};

// The type of a resource or bookmark. A property's description also has the types of pools and vdevs.
enum rlibzfs_type {
    // A filesystem.
    RLIBZFS_TYPE_FILESYSTEM = 1,
    // A snapshot of a filesystem or volume.
    RLIBZFS_TYPE_SNAPSHOT = 2,
    // A volume.
    RLIBZFS_TYPE_VOLUME = 4,
    // A pool.
    RLIBZFS_TYPE_POOL = 8,
    // A bookmark of a filesystem or volume.
    RLIBZFS_TYPE_BOOKMARK = 16,
    // A vdev.
    RLIBZFS_TYPE_VDEV = 32,
};

// Yes or no, where there can be neither.
enum rlibzfs_tristate {
    // Not known, or not given.
    RLIBZFS_UNSET = 0,
    // No.
    RLIBZFS_NO = 1,
    // Yes.
    RLIBZFS_YES = 2,
};

// The ZFS module, which `rlibzfs_open()` opens.
struct rlibzfs;

// How `rlibzfs_open()` sets up the handle.
struct rlibzfs_open_args {
    // What goes in front of each line that a change logs to a pool's history, or NULL for `truenas-rlibzfs: `.
    const char *history_prefix;
    // Logs nothing to a pool's history.
    bool no_history;
};

// The release of the loaded ZFS module.
struct rlibzfs_module_version {
    // The first number, such as 2 of `2.4.1-1`.
    uint32_t major;
    // The second number.
    uint32_t minor;
    // The third number.
    uint32_t patch;
    // What follows the `-`, such as `1` or `rc2`.
    const char *release;
};

// A pool feature that the loaded module supports.
struct rlibzfs_pool_feature {
    // The GUID that pools record, such as `com.delphix:async_destroy`.
    const char *guid;
    // The name, which pool properties have after `feature@`.
    const char *name;
    // What the feature does.
    const char *description;
    // Whether a module without the feature can import a pool in which it is active, read-only.
    bool readonly_compatible;
    // Whether the feature is needed to read the pool's meta object set.
    bool required_for_mos;
    // Whether enabling the feature activates it.
    bool activate_on_enable;
    // Whether the resources that use the feature are what activate it.
    bool per_dataset;
};

// Pool features.
struct rlibzfs_pool_features {
    // The features.
    const struct rlibzfs_pool_feature *items;
    // How many there are.
    size_t count;
};

// What the loaded module says of a property.
struct rlibzfs_property_info {
    // The name.
    const char *name;
    // How the value is typed.
    enum rlibzfs_property_type prop_type;
    // The default value as text, which is empty when there is none.
    const char *default_value;
    // The values that the property takes, as `zfs get` describes them, such as `on | off`.
    const char *values;
    // Whether the property cannot be set.
    bool readonly;
    // Whether the property can be set only at creation.
    bool setonce;
    // Whether a listing of every property shows it.
    bool visible;
    // The types of resource that have the property, such as `filesystem`. A pool's or vdev's names none.
    const char *const *datasets;
    // How many there are.
    size_t num_datasets;
};

// What the loaded module says of its properties.
struct rlibzfs_property_infos {
    // The properties.
    const struct rlibzfs_property_info *items;
    // How many there are.
    size_t count;
};

// A value of an index property.
struct rlibzfs_index_value {
    // The name.
    const char *name;
    // The number that the kernel stores for it.
    uint64_t value;
};

// What ZFS has registered of a property.
struct rlibzfs_prop_desc {
    // The name.
    const char *name;
    // How the value is typed.
    enum rlibzfs_property_type prop_type;
    // The default of a number, or the number of an index property's default value.
    uint64_t default_number;
    // The default of a string property, or NULL when it has none.
    const char *default_string;
    // When the property can be set.
    enum rlibzfs_property_attr attr;
    // The types that have the property, as `RLIBZFS_TYPE_*` added up.
    uint32_t types;
    // The values of an index property. A number can have more than one name, and `zfs` prints the first.
    const struct rlibzfs_index_value *values;
    // How many there are.
    size_t num_values;
};

// What ZFS has registered of a pool feature.
struct rlibzfs_feature_desc {
    // The GUID that pools record, such as `com.delphix:async_destroy`.
    const char *guid;
    // The name, which pool properties have after `feature@`.
    const char *name;
    // How the feature behaves, as `RLIBZFS_FEATURE_*` added up.
    uint32_t flags;
    // The names of the features that it needs.
    const char *const *depends;
    // How many there are.
    size_t num_depends;
};

// Names of pools, resources or properties.
struct rlibzfs_names {
    // The names.
    const char *const *items;
    // How many there are.
    size_t count;
};

// An nvlist in its native encoding, which `nvlist_unpack()` of libnvpair reads.
struct rlibzfs_nvlist {
    // The packed list, or NULL when there is none. One that nests more than 20 lists deep, which the kernel never
    // writes, is left out as well.
    const void *bytes;
    // How many bytes it takes.
    size_t size;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// Frees what a call returned, with all that it points to. NULL is ignored.
//
// It takes only a pointer that the header does not declare `const`. It ends the program for a listing's item, or for
// a pointer that it can tell is not from this library, as `free()` does for one that is not from `malloc()`.
void rlibzfs_free(void *result);

// Opens the ZFS module. It fails with `ENOTSUP` for a ZFS release other than 2.4, or a kernel before Linux 6.18.
struct rlibzfs *rlibzfs_open(const struct rlibzfs_open_args *args);

// Closes the module. Listings and other results stay as they are and can be used and freed later. NULL is ignored.
void rlibzfs_close(struct rlibzfs *zfs);

// The release of the loaded ZFS module, which belongs to the handle.
const struct rlibzfs_module_version *rlibzfs_version(const struct rlibzfs *zfs);

// What goes in front of the lines that changes log, which belongs to the handle, or NULL when they log none.
const char *rlibzfs_history_prefix(const struct rlibzfs *zfs);

// The pool features that the loaded module supports.
struct rlibzfs_pool_features *rlibzfs_supported_pool_features(const struct rlibzfs *zfs);

// The properties of a class that the loaded module supports.
struct rlibzfs_property_infos *rlibzfs_supported_properties(const struct rlibzfs *zfs,
                                                            enum rlibzfs_property_class of);

// Every property of a class, in ZFS's order. The array is not freed.
const struct rlibzfs_prop_desc *rlibzfs_property_descs(enum rlibzfs_property_class of,
                                                       size_t *count);

// The property of a class that has the name. It is not freed.
const struct rlibzfs_prop_desc *rlibzfs_property_desc(enum rlibzfs_property_class of,
                                                      const char *name);

// The names of the properties in a set, which go into `props` of a read's arguments and their number into
// `num_props`. The array is not freed.
const char *const *rlibzfs_property_set_names(enum rlibzfs_property_set set,
                                              size_t *count);

// Every pool feature that the library knows, in ZFS's order. `rlibzfs_supported_pool_features()` tells which ones the
// loaded module has. The array is not freed.
const struct rlibzfs_feature_desc *rlibzfs_features(size_t *count);

// The name of a type, such as `filesystem`, or NULL for one that no resource or bookmark has. It is not freed.
const char *rlibzfs_type_name(enum rlibzfs_type kind);

// Checks that a new pool could have the name. The error's text says which rule the name breaks.
int rlibzfs_check_pool_name(const char *name);

// Checks that a resource or bookmark of the type could have the name. The error's text says which rule the name
// breaks.
int rlibzfs_check_resource_name(const char *name,
                                enum rlibzfs_type kind);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_BASE_H */
