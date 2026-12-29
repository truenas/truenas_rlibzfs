/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/*
 * libtruenas_rlibzfs reads and changes ZFS pools and resources through
 * /dev/zfs, without libzfs. A program links with -ltruenas_rlibzfs.
 *
 * Every call keeps these rules:
 *
 * Arguments. Zero the struct, then set what the call needs. Zero or NULL means
 * the default, and a NULL struct means all defaults. Something that the call
 * cannot do without fails with EINVAL when it is not given, as an unlisted
 * value of an enum does. Names are UTF-8. The library keeps no pointer that it
 * is given after the call returns.
 *
 * Errors. A call that returns a pointer returns NULL when it fails, and any
 * other returns -1. errno says why, with a number of errno.h or from 1024 up
 * one of ZFS's own (zfs_errno_t). rlibzfs_last_error() has the details for the
 * calling thread, until its next call that fails: a code for the reason, the
 * area that the code is in, such as keys or pools, and a text for a log. NULL
 * with errno 0 is no failure: there was nothing to return.
 *
 * Results. A pointer that is not const is the program's, which frees it with
 * rlibzfs_free(), together with all that it points to. Only the handle and the
 * listings have a _close() of their own. A const pointer belongs to the
 * library, the handle or the listing that it came from. A program changes
 * nothing that a result points to. Numbers, yes or no answers and what a change
 * has to report go where the last argument points, which can be NULL.
 *
 * Vdevs. A call that takes a device or vdev of a pool takes the name that
 * zpool status shows, such as sda or mirror-0, the path of a device, or a GUID.
 *
 * Changes. A call that changes a pool or resource logs a line to the pool's
 * history. When it fails, change_applied in the error says whether the change
 * was made all the same, and only a step after it failed.
 *
 * Absent values are NULL, or RLIBZFS_NONE for a number.
 *
 * Enums. The states of pools and vdevs have the kernel's numbers, and a newer
 * module can report one that is not listed here.
 *
 * Listings work like opendir(), readdir() and closedir(). A call opens one, its
 * _read() returns the next item and its _close() ends it. The item lasts until
 * the next _read() or the _close(). At the end _read() returns NULL with
 * errno 0, so there is no need to clear errno first. After an item that failed,
 * _read() goes on with the next where it can, and otherwise ends.
 *
 * Threads can share a handle, but not use one listing at the same time. A
 * child of fork() opens a handle of its own.
 */

#ifndef TRUENAS_RLIBZFS_H
#define TRUENAS_RLIBZFS_H

#include "truenas_rlibzfs/base.h"         /* the handle, freeing results, and the tables of properties and features */
#include "truenas_rlibzfs/error.h"        /* why a call failed */
#include "truenas_rlibzfs/props.h"        /* the values of properties */
#include "truenas_rlibzfs/key.h"          /* encryption keys */
#include "truenas_rlibzfs/resource.h"     /* filesystems and volumes, their mounts and user space */
#include "truenas_rlibzfs/snapshot.h"     /* snapshots, bookmarks and holds */
#include "truenas_rlibzfs/vdev.h"         /* vdevs, their statistics and the labels of devices */
#include "truenas_rlibzfs/pool.h"         /* pools */
#include "truenas_rlibzfs/events.h"       /* events, the history and the error log of pools */
#include "truenas_rlibzfs/replication.h"  /* send, receive and local replication */

#endif  /* TRUENAS_RLIBZFS_H */
