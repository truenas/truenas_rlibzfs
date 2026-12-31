/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/* A part of truenas_rlibzfs.h, which has the rules that every call keeps. */

#ifndef TRUENAS_RLIBZFS_REPLICATION_H
#define TRUENAS_RLIBZFS_REPLICATION_H

/* Made by cbindgen from crates/truenas_rlibzfs_capi/src. Do not edit it. */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include "base.h"
#include "error.h"
#include "key.h"
#include "props.h"

// A way for another thread to stop a local replication.
struct rlibzfs_replication_cancel;

// Where a send writes how far it has got, for another thread to read with `rlibzfs_send_status()`.
struct rlibzfs_send_progress;

// How far a send has got with the stream that it is writing.
struct rlibzfs_send_status {
    // The snapshot whose stream it is.
    const char *snapshot;
    // What the stream starts from if it is incremental, or NULL.
    const char *from_name;
    // Bytes written so far.
    uint64_t bytes;
    // Blocks read so far.
    uint64_t blocks;
    // The size in bytes that the kernel expects the stream to have.
    uint64_t estimate;
    // Which stream of the send it is, from 0. A send of several snapshots writes a stream for each.
    size_t stream_index;
    // How many streams the send writes.
    size_t stream_count;
};

// A stream, in the terms of `zfs send`.
struct rlibzfs_send_stream {
    // The snapshot to send. It has to be given.
    const char *snapshot;
    // The snapshot or bookmark that an incremental stream starts from, as `zfs send -i` takes it, or NULL for a full
    // stream.
    const char *from_name;
    // Sends each snapshot after `from_name` too, as `zfs send -I` does.
    bool intermediates;
    // Sends the filesystem or volume with everything beneath it, their properties and their snapshots, as
    // `zfs send -R` does.
    bool replicate;
    // Sends the properties, as `zfs send -p` does.
    bool properties;
    // Sends blocks larger than 128 KiB as they are, as `zfs send -L` does.
    bool large_blocks;
    // Sends blocks that are embedded in their block pointers as they are, as `zfs send -e` does.
    bool embed_data;
    // Sends blocks as they are compressed on disk, as `zfs send -c` does.
    bool compressed;
    // Sends blocks as they are encrypted on disk, as `zfs send -w` does, which needs no key. It implies the three
    // above.
    bool raw;
};

// What `rlibzfs_send()` sends.
struct rlibzfs_send_args {
    // The stream.
    struct rlibzfs_send_stream stream;
    // The descriptor that the stream goes to. It is open for writing and does not have `O_NONBLOCK`.
    int output;
    // Where another thread can read how far the send has got, or NULL.
    const struct rlibzfs_send_progress *progress;
};

// The rest of a stream that a resumable receive broke off, in the terms of `zfs send -t`. Its flags add to what the
// token says of the stream.
struct rlibzfs_resume_stream {
    // The `receive_resume_token` property of what was being received. It has to be given.
    const char *token;
    // As in `struct rlibzfs_send_stream`.
    bool large_blocks;
    // As in `struct rlibzfs_send_stream`.
    bool embed_data;
    // As in `struct rlibzfs_send_stream`.
    bool compressed;
    // As in `struct rlibzfs_send_stream`.
    bool raw;
};

// What `rlibzfs_resume_send()` sends.
struct rlibzfs_resume_send_args {
    // The stream.
    struct rlibzfs_resume_stream stream;
    // The descriptor that the stream goes to, as for `rlibzfs_send()`.
    int output;
    // Where another thread can read how far the send has got, or NULL.
    const struct rlibzfs_send_progress *progress;
};

// What a `receive_resume_token` says about the stream that was being received, and how far that got.
struct rlibzfs_resume_token {
    // The snapshot that was sent, by its name where it was sent from.
    const char *to_name;
    // Its GUID.
    uint64_t to_guid;
    // The GUID of what an incremental stream starts from.
    uint64_t from_guid;
    // The object that the receive got to.
    uint64_t object;
    // The offset in that object.
    uint64_t offset;
    // Bytes received.
    uint64_t bytes;
    // Whether the stream has large blocks.
    bool large_blocks;
    // Whether the stream has embedded blocks.
    bool embed_data;
    // Whether the stream has compressed blocks.
    bool compressed;
    // Whether the stream is raw.
    bool raw;
    // Whether the stream sent what a receive that broke off had received.
    bool saved;
    // The GUIDs of the snapshots that the stream was redacted with, or NULL if it was not redacted.
    const uint64_t *redact_snaps;
    // How many there are.
    size_t num_redact_snaps;
    // The GUIDs of the snapshots that the bookmark it starts from was redacted with, or NULL if that was not redacted.
    const uint64_t *book_redact_snaps;
    // How many there are.
    size_t num_book_redact_snaps;
};

// What `rlibzfs_receive()` receives.
struct rlibzfs_receive_args {
    // The filesystem or volume that the stream makes or adds to, or the snapshot that a stream of one snapshot makes.
    // What a stream has beneath the filesystem that it sends goes beneath this one. It has to be given.
    const char *target;
    // The descriptor that the stream is read from, up to its last record and no further. It does not have
    // `O_NONBLOCK`.
    int input;
    // Rolls the target back to the snapshot that an incremental stream starts from, and replaces it with a full stream
    // when it has no snapshots, as `zfs receive -F` does. A stream of a tree also destroys what its sender destroyed.
    bool force;
    // Keeps what was received when the receive breaks off, so that `rlibzfs_resume_send()` can send the rest.
    bool resumable;
    // Mounts nothing, as `zfs receive -u` does.
    bool no_mount;
    // The snapshot that the stream of one snapshot becomes a clone of, or NULL.
    const char *origin;
    // Properties to set on what is received, whatever the stream has for them.
    const struct rlibzfs_new_prop *props;
    // How many there are.
    size_t num_props;
    // The names of properties of the stream that are not received, as `zfs receive -x` takes them. None of them can be
    // among `props`.
    const char *const *exclude;
    // How many there are.
    size_t num_exclude;
    // The key that makes what is received an encryption root, or NULL. A raw stream keeps the key that it was
    // encrypted with.
    const struct rlibzfs_new_encryption *encryption;
};

// A property that a receive could not set.
struct rlibzfs_property_not_received {
    // The filesystem, volume or snapshot.
    const char *resource;
    // The name of the property.
    const char *property;
    // Why, as a number of `errno.h`.
    int errnum;
};

// What a receive did, with what `zfs receive` would warn of.
struct rlibzfs_receive_summary {
    // The snapshots received, in the order of the stream.
    const char *const *received;
    // How many there are.
    size_t num_received;
    // The snapshots of the stream that the target had already.
    const char *const *skipped;
    // How many there are.
    size_t num_skipped;
    // The properties that could not be set.
    const struct rlibzfs_property_not_received *property_errors;
    // How many there are.
    size_t num_property_errors;
    // The filesystems and volumes that keep properties of an earlier receive, which could not be cleared.
    const char *const *not_cleared;
    // How many there are.
    size_t num_not_cleared;
    // An error for each filesystem that could not be mounted, whose `subject` names it.
    const struct rlibzfs_error *not_mounted;
    // How many there are.
    size_t num_not_mounted;
    // Bytes of the stream that the kernel read.
    uint64_t bytes_read;
};

// What `rlibzfs_local_replicate()` replicates. The stream is in one of `stream` and `resumed`. The fields from
// `target` to `encryption` are those of `struct rlibzfs_receive_args`.
struct rlibzfs_local_replicate_args {
    // The stream to send, or NULL.
    const struct rlibzfs_send_stream *stream;
    // The rest of a stream that broke off, or NULL. What it adds is kept too when it breaks off again, whatever
    // `resumable` says.
    const struct rlibzfs_resume_stream *resumed;
    // The filesystem, volume or snapshot that the stream goes to. It has to be given.
    const char *target;
    // Rolls the target back or replaces it.
    bool force;
    // Keeps what was received when the replication breaks off.
    bool resumable;
    // Mounts nothing, as `zfs receive -u` does.
    bool no_mount;
    // The snapshot that the stream of one snapshot becomes a clone of, or NULL.
    const char *origin;
    // Properties to set on what is received.
    const struct rlibzfs_new_prop *props;
    // How many there are.
    size_t num_props;
    // The names of properties of the stream that are not received, none of which can be among `props`.
    const char *const *exclude;
    // How many there are.
    size_t num_exclude;
    // The key that makes what is received an encryption root, or NULL.
    const struct rlibzfs_new_encryption *encryption;
    // Where another thread can read how far the send has got, or NULL.
    const struct rlibzfs_send_progress *progress;
    // What another thread can stop the replication with, or NULL. A replication that can be stopped is a little
    // slower.
    const struct rlibzfs_replication_cancel *cancel;
    // The size in bytes of the pipe between the send and the receive, or 0 for 1 MiB. The kernel rounds it up. When it
    // refuses the size, the pipe has 1 MiB.
    size_t pipe_size;
};

#ifdef __cplusplus
extern "C" {
#endif // __cplusplus

// Makes the progress of a send, which only one send at a time can use. The program frees it with `rlibzfs_free()` once
// the send has returned and no thread reads it any more.
struct rlibzfs_send_progress *rlibzfs_new_send_progress(void);

// Reads how far a send has got. It returns NULL with `errno` 0 while the send writes no stream. Only the process that
// sends can read it.
struct rlibzfs_send_status *rlibzfs_send_status(const struct rlibzfs *zfs,
                                                const struct rlibzfs_send_progress *progress);

// Writes a stream, as `zfs send` does. It returns once all of it is written. The kernel sends `SIGPIPE` to the calling
// thread when the reader of a pipe goes away, which ends a program that neither ignores nor blocks it.
int rlibzfs_send(const struct rlibzfs *zfs,
                 const struct rlibzfs_send_args *args);

// The size in bytes that the kernel expects a stream to have, as `zfs send -nv` prints it.
int rlibzfs_estimate_send_size(const struct rlibzfs *zfs,
                               const struct rlibzfs_send_stream *stream,
                               uint64_t *size);

// Writes the rest of a stream that a resumable receive broke off, as `zfs send -t` does.
int rlibzfs_resume_send(const struct rlibzfs *zfs, const struct rlibzfs_resume_send_args *args);

// Decodes a `receive_resume_token`, as `zfs send -nvt` does.
struct rlibzfs_resume_token *rlibzfs_decode_resume_token(const char *token);

// Receives a stream, as `zfs receive` does. `summary` gets what it received. When it fails, the snapshots of the
// stream before the one that failed stay received.
int rlibzfs_receive(const struct rlibzfs *zfs,
                    const struct rlibzfs_receive_args *args,
                    struct rlibzfs_receive_summary **summary);

// Discards what a resumable receive kept when it broke off, as `zfs receive -A` does. That is the filesystem or volume
// itself if the receive made it.
int rlibzfs_abort_resumable_receive(const struct rlibzfs *zfs,
                                    const char *resource);

// Makes a way to stop local replications. The program frees it with `rlibzfs_free()` once they have returned and no
// thread uses it any more.
struct rlibzfs_replication_cancel *rlibzfs_new_replication_cancel(void);

// Stops the local replications that were given `cancel`, and any that are given it later. One whose stream had not all
// been moved fails with `RLIBZFS_E_REPLICATION_CANCELLED`.
int rlibzfs_cancel_replication(const struct rlibzfs_replication_cancel *cancel);

// Sends a stream and receives it on this host, as `zfs send | zfs receive` does. `summary` gets what it received.
int rlibzfs_local_replicate(const struct rlibzfs *zfs,
                            const struct rlibzfs_local_replicate_args *args,
                            struct rlibzfs_receive_summary **summary);

#ifdef __cplusplus
}  // extern "C"
#endif  // __cplusplus

#endif  /* TRUENAS_RLIBZFS_REPLICATION_H */
