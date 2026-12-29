/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_PROPS_H
#define TRUENAS_RLIBZFS_PROPS_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"

// How a value is typed.
enum rlibzfs_value_type {
    // A number, in `number`.
    RLIBZFS_VALUE_TYPE_NUMBER = 1,
    // One of the values of an index property. `number` has its number and `text` its name, which is NULL when the
    // property has no name for the number.
    RLIBZFS_VALUE_TYPE_INDEX = 2,
    // Text, in `text`.
    RLIBZFS_VALUE_TYPE_STRING = 3,
    // Names, in `names`: a snapshot's clones.
    RLIBZFS_VALUE_TYPE_NAMES = 4,
    // GUIDs, in `guids`: those of the snapshots that a resource was redacted with.
    RLIBZFS_VALUE_TYPE_GUIDS = 5,
};

// Where the value of a property comes from.
enum rlibzfs_source {
    // The value is a statistic or is fixed, so it has no source.
    RLIBZFS_SOURCE_NONE = 0,
    // Nothing set the property.
    RLIBZFS_SOURCE_DEFAULT = 1,
    // It is set for as long as the pool is imported or the filesystem is mounted.
    RLIBZFS_SOURCE_TEMPORARY = 2,
    // It is set on the object itself.
    RLIBZFS_SOURCE_LOCAL = 3,
    // It is inherited from the resource in `source_name`.
    RLIBZFS_SOURCE_INHERITED = 4,
    // It was received in a send stream.
    RLIBZFS_SOURCE_RECEIVED = 5,
};

// A property that an object has.
struct rlibzfs_prop {
    // The name.
    const char *name;
    // How the value is typed, which says where it is.
    enum rlibzfs_value_type value_type;
    // The value of a number or index property, or `RLIBZFS_NONE`.
    uint64_t number;
    // The value of a string property, the name of an index property's value, or NULL.
    const char *text;
    // The names of a value that is a list of them.
    const char *const *names;
    // How many there are.
    size_t num_names;
    // The GUIDs of a value that is a list of them.
    const uint64_t *guids;
    // How many there are.
    size_t num_guids;
    // Where the value comes from.
    enum rlibzfs_source source;
    // The resource that the property is inherited from, or NULL. It is empty for a pool's or vdev's.
    const char *source_name;
};

// The properties of an object: those that ZFS defines, in its order, and then the user properties, whose names hold a
// colon.
struct rlibzfs_props {
    // The properties.
    const struct rlibzfs_prop *items;
    // How many there are.
    size_t count;
};

// A property to set, with its value either in `text` or in `number`.
struct rlibzfs_new_prop {
    // The name of the property. That of a user property holds a colon. It has to be given.
    const char *name;
    // The value as text: that of a string or user property, the name of an index property's value, such as `lz4` or
    // `off`, or `none` for a number property that takes it. NULL when the value is in `number`.
    const char *text;
    // The value of a number property, which for a size is in bytes, or the number of an index property's value.
    uint64_t number;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// The property with the name, or NULL when the object has none or it was not asked for. NULL has no properties.
const struct rlibzfs_prop *rlibzfs_find_prop(const struct rlibzfs_props *props,
                                             const char *name);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_PROPS_H */
