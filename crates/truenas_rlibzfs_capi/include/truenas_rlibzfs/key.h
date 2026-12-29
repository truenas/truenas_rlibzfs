/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_KEY_H
#define TRUENAS_RLIBZFS_KEY_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"

// The format of a key.
enum rlibzfs_key_format {
    // 32 bytes of any value.
    RLIBZFS_KEY_FORMAT_RAW = 1,
    // 64 hex digits.
    RLIBZFS_KEY_FORMAT_HEX = 2,
    // A passphrase, which is 8 to 512 bytes long.
    RLIBZFS_KEY_FORMAT_PASSPHRASE = 3,
};

// The key that `rlibzfs_load_encryption_key()` loads and `rlibzfs_check_encryption_key()` checks. It is in `key`, in
// the file at `location`, or, when neither is given, in the file that the `keylocation` of the resource names.
struct rlibzfs_load_encryption_key_args {
    // The encryption root. It has to be given.
    const char *resource;
    // The key in the `keyformat` of the resource, or NULL. The library copies it only into memory from
    // `memfd_secret()`. The program wipes its own copy.
    const void *key;
    // The size of `key` in bytes.
    size_t key_size;
    // The `file:///` URI of the file, or NULL.
    const char *location;
};

// A new key, which is either in `key` or in the file at `location`.
struct rlibzfs_new_encryption {
    // The format of the key. It has to be given.
    enum rlibzfs_key_format format;
    // The key, or NULL. The library copies it only into memory from `memfd_secret()`. The program wipes its own copy.
    const void *key;
    // The size of `key` in bytes.
    size_t key_size;
    // The `file:///` URI of the file, or NULL. It becomes the `keylocation`, which is `prompt` for a key in `key`.
    const char *location;
    // How many PBKDF2 iterations turn a passphrase into the wrapping key, or 0 for 1300000, which is the least that is
    // allowed.
    uint64_t pbkdf2_iterations;
};

// What `rlibzfs_change_encryption_key()` changes.
struct rlibzfs_change_encryption_key_args {
    // The encrypted resource. It has to be given.
    const char *resource;
    // The new key.
    struct rlibzfs_new_encryption encryption;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// Loads the key of an encryption root, as `zfs load-key` does. It mounts nothing. A wrong key fails with `EACCES`.
int rlibzfs_load_encryption_key(const struct rlibzfs *zfs,
                                const struct rlibzfs_load_encryption_key_args *args);

// Whether a key is that of an encryption root, without loading it. What cannot be a key in the `keyformat` of the
// resource is not its key either.
int rlibzfs_check_encryption_key(const struct rlibzfs *zfs,
                                 const struct rlibzfs_load_encryption_key_args *args,
                                 bool *is_key);

// Unloads the key of an encryption root, as `zfs unload-key` does. It fails with `EBUSY` while a resource that needs
// the key is mounted or open.
int rlibzfs_unload_encryption_key(const struct rlibzfs *zfs,
                                  const char *resource);

// Changes the key of an encrypted resource, as `zfs change-key` does. The key that it has now has to be loaded. A
// resource that used the key of its parent becomes an encryption root.
int rlibzfs_change_encryption_key(const struct rlibzfs *zfs,
                                  const struct rlibzfs_change_encryption_key_args *args);

// Makes an encryption root use the key of its parent, as `zfs change-key -i` does. Both keys have to be loaded.
int rlibzfs_inherit_encryption_key(const struct rlibzfs *zfs,
                                   const char *resource);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_KEY_H */
