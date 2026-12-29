/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include <fcntl.h>
#include <unistd.h>

#include "ctest.h"

#define NEW "ctest-new"
#define A FILES "/a"
#define B FILES "/b"
#define C FILES "/c"

static void
prints(const char *command, const char *expected)
{
	char *printed = output("%s", command);

	SAME(printed, expected);
	free(printed);
}

/* The vdevs that zpool status shows, on one line. */
static void
layout_is(const char *expected)
{
	prints("zpool status -P " NEW " | sed -n '/ONLINE/s/^\t *\\([^ \t]*\\).*/\\1/p' | tr '\\n' ' '", expected);
}

static void
wait_for(struct rlibzfs *zfs, enum rlibzfs_wait_activity activity)
{
	const struct rlibzfs_wait_for_activity_args args = { .pool = NEW, .activity = activity };

	WORKS(rlibzfs_wait_for_activity(zfs, &args, NULL) == 0);
}

static void
test_upgrade(struct rlibzfs *zfs)
{
	const char *const feature = "lz4_compress";
	const struct rlibzfs_new_prop comment = { .name = "comment", .text = "set" };
	const struct rlibzfs_set_pool_properties_args set = {
		.pool = NEW, .props = &comment, .num_props = 1, .features = &feature, .num_features = 1,
	};
	struct rlibzfs_upgrade_pool_args args = { .pool = NEW, .dry_run = true };
	struct rlibzfs_pool_upgrade *first, *second;

	WORKS(rlibzfs_set_pool_properties(zfs, &set) == 0);
	prints("zpool get -Ho value comment,feature@lz4_compress,feature@fast_dedup " NEW " | tr '\\n' ' '",
	    "set active disabled ");
	WORKS(rlibzfs_upgrade_pool(zfs, &args, &first) == 0);
	args.dry_run = false;
	WORKS(rlibzfs_upgrade_pool(zfs, &args, &second) == 0);
	CHECK(first->num_features > 20 && second->num_features == first->num_features && !first->feature_flags);
	rlibzfs_free(first);
	rlibzfs_free(second);
	WORKS(rlibzfs_upgrade_pool(zfs, &args, &first) == 0);
	CHECK(first->num_features == 0);
	rlibzfs_free(first);
	prints("zpool get -Ho value feature@fast_dedup " NEW, "enabled");
}

static void
test_upkeep(struct rlibzfs *zfs)
{
	const struct rlibzfs_scan_pool_args scan = { .pool = NEW, .scan = RLIBZFS_POOL_SCAN_SCRUB };
	const struct rlibzfs_trim_pool_args trim = { .pool = NEW, .trim = RLIBZFS_POOL_TRIM_START };
	const struct rlibzfs_prune_dedup_table_args prune = { .pool = NEW, .percentage = 50 };
	const struct rlibzfs_clear_pool_errors_args clear = { .pool = NEW };
	const struct rlibzfs_wait_for_activity_args removal = { .pool = NEW, .activity = RLIBZFS_WAIT_ACTIVITY_REMOVE };
	bool waited = true;

	WORKS(rlibzfs_scan_pool(zfs, &scan) == 0);
	wait_for(zfs, RLIBZFS_WAIT_ACTIVITY_SCRUB);
	prints("zpool status " NEW " | grep -o 'scrub repaired'", "scrub repaired");
	WORKS(rlibzfs_trim_pool(zfs, &trim) == 0);
	wait_for(zfs, RLIBZFS_WAIT_ACTIVITY_TRIM);
	prints("zpool status -t " NEW " | grep -o '100% trimmed'", "100% trimmed");
	WORKS(rlibzfs_wait_for_activity(zfs, &removal, &waited) == 0 && !waited);
	WORKS(rlibzfs_sync_pool(zfs, NEW) == 0);
	CHECK(rlibzfs_sync_pool(zfs, NEW "2") == -1);
	FAILED(RLIBZFS_E_POOL_NOT_FOUND, ENOENT);
	WORKS(rlibzfs_prefetch_pool(zfs, NEW) == 0);
	WORKS(rlibzfs_prune_dedup_table(zfs, &prune) == 0);
	WORKS(rlibzfs_clear_pool_errors(zfs, &clear) == 0);
	prints("zpool history " NEW " | sed -n 's/.*truenas-rlibzfs: zpool //p' | tail -n 5 | tr '\n' ' '",
	    "scrub " NEW " trim " NEW " prefetch " NEW " ddtprune -p 50 " NEW " clear " NEW " ");
}

static void
test_vdevs(struct rlibzfs *zfs)
{
	const struct rlibzfs_new_device cache = { .path = C, .is_file = true };
	const struct rlibzfs_add_vdevs_args add = { .pool = NEW, .vdevs = { .cache = &cache, .num_cache = 1 } };
	const struct rlibzfs_attach_vdev_args attach = {
		.pool = NEW, .device = A, .new_device = { .path = B, .is_file = true },
	};
	const struct rlibzfs_replace_vdev_args replace = {
		.pool = NEW, .device = B, .new_device = { .path = C, .is_file = true },
	};
	const struct rlibzfs_offline_device_args offline = { .pool = NEW, .device = B };
	const struct rlibzfs_online_device_args online = { .pool = NEW, .device = B };
	enum rlibzfs_vdev_state state = RLIBZFS_VDEV_STATE_UNKNOWN;
	size_t cleared = 0;
	int file;

	WORKS(rlibzfs_add_vdevs(zfs, &add) == 0);
	layout_is(NEW " " A " " C " ");
	WORKS(rlibzfs_remove_vdev(zfs, NEW, C) == 0);
	WORKS(rlibzfs_attach_vdev(zfs, &attach) == 0);
	wait_for(zfs, RLIBZFS_WAIT_ACTIVITY_RESILVER);
	layout_is(NEW " mirror-0 " A " " B " ");

	WORKS(rlibzfs_offline_device(zfs, &offline) == 0);
	prints("zpool status -P " NEW " | awk '$1 == \"" B "\" {print $2}'", "OFFLINE");
	WORKS(rlibzfs_online_device(zfs, &online, &state) == 0 && state == RLIBZFS_VDEV_STATE_HEALTHY);
	wait_for(zfs, RLIBZFS_WAIT_ACTIVITY_RESILVER);

	WORKS(rlibzfs_replace_vdev(zfs, &replace) == 0);
	wait_for(zfs, RLIBZFS_WAIT_ACTIVITY_REPLACE);
	layout_is(NEW " mirror-0 " A " " C " ");
	WORKS(rlibzfs_detach_vdev(zfs, NEW, C) == 0);
	layout_is(NEW " " A " ");
	CHECK(rlibzfs_detach_vdev(zfs, NEW, A) == -1);
	FAILED(RLIBZFS_E_KERNEL_FAILED, ENOTSUP);
	CHECK(rlibzfs_cancel_vdev_removal(zfs, NEW) == -1);
	FAILED(RLIBZFS_E_KERNEL_FAILED, ENOANO);

	file = open(C, O_RDWR);
	WORKS(rlibzfs_clear_vdev_label(file, &cleared) == 0 && cleared == 4);
	WORKS(rlibzfs_clear_vdev_label(file, &cleared) == 0 && cleared == 0);
	close(file);
}

void
test_maintaining(struct rlibzfs *zfs)
{
	free(output("truncate -s 128M " A " " B " " C " && zpool create -d -O mountpoint=none " NEW " " A));
	test_upgrade(zfs);
	test_upkeep(zfs);
	test_vdevs(zfs);
	free(output("zpool destroy " NEW " && rm " A " " B " " C));
}
