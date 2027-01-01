/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include "ctest.h"

#define NEW "ctest-new"
#define DISKS FILES "/new"
#define COPIES FILES "/copies"

static const struct rlibzfs_new_device disks[] = {
	{ .path = DISKS "/a", .is_file = true },
	{ .path = DISKS "/b", .is_file = true },
	{ .path = DISKS "/c", .is_file = true },
	{ .path = DISKS "/log", .is_file = true },
	{ .path = DISKS "/cache", .is_file = true },
	{ .path = DISKS "/spare", .is_file = true },
};

static bool
exists(struct rlibzfs *zfs, const char *pool)
{
	bool exists = false;

	WORKS(rlibzfs_pool_exists(zfs, pool, &exists) == 0);
	return (exists);
}

static void
prints(const char *command, const char *expected)
{
	char *printed = output("%s", command);

	SAME(printed, expected);
	free(printed);
}

/* The one pool that the search finds, whose listing the program closes. */
static const struct rlibzfs_importable_pool *
only(struct rlibzfs *zfs, const struct rlibzfs_importable_pools_args *args, struct rlibzfs_importable_pools **list)
{
	const struct rlibzfs_importable_pool *pool;

	*list = rlibzfs_importable_pools(zfs, args);
	WORKS(*list != NULL);
	pool = rlibzfs_importable_pools_read(*list);
	WORKS(pool != NULL);
	return (pool);
}

static void
test_create(struct rlibzfs *zfs)
{
	static const char key[] = "0123456789abcdefghijklmnopqrstuv";
	const struct rlibzfs_new_encryption encryption = {
		.format = RLIBZFS_KEY_FORMAT_RAW, .key = key, .key_size = 32,
	};
	const struct rlibzfs_vdev_spec raidz = { .layout = RLIBZFS_VDEV_LAYOUT_RAIDZ1, .devices = disks, .num_devices = 3 };
	const struct rlibzfs_vdev_spec log = { .devices = &disks[3], .num_devices = 1 };
	const struct rlibzfs_new_prop comment = { .name = "comment", .text = "made by ctest" };
	const struct rlibzfs_new_prop root_props[] = {
		{ .name = "mountpoint", .text = DISKS "/mnt" }, { .name = "compression", .text = "zstd" },
	};
	const char *const disabled = "draid";
	struct rlibzfs_create_pool_args args = {
		.name = NEW,
		.vdevs = {
			.storage = &raidz, .num_storage = 1, .special = &log, .num_special = 1,
			.cache = &disks[4], .num_cache = 1, .spares = &disks[5], .num_spares = 1,
		},
		.props = &comment, .num_props = 1,
		.disabled_features = &disabled, .num_disabled_features = 1,
		.root_props = root_props, .num_root_props = 2,
		.encryption = &encryption, .dry_run = true, .mount = true,
	};

	free(output("mkdir " DISKS " && cd " DISKS " && truncate -s 128M a b c log cache spare"));
	CHECK(rlibzfs_create_pool(zfs, &args) == -1);
	FAILED(RLIBZFS_E_POOL_VDEV, EINVAL);
	args.vdevs.special = NULL;
	args.vdevs.num_special = 0;
	args.vdevs.log = &log;
	args.vdevs.num_log = 1;
	WORKS(rlibzfs_create_pool(zfs, &args) == 0);
	CHECK(!exists(zfs, NEW));
	args.dry_run = false;
	WORKS(rlibzfs_create_pool(zfs, &args) == 0);
	CHECK(rlibzfs_create_pool(zfs, &args) == -1);
	FAILED(RLIBZFS_E_KERNEL_FAILED, EEXIST);
	prints("zpool status -P " NEW " | sed -n '/config:/,/errors:/s/^\t *\\([^ \t]*\\).*/\\1/p' | tr '\\n' ' '",
	    "NAME " NEW " raidz1-0 " DISKS "/a " DISKS "/b " DISKS "/c logs " DISKS "/log cache " DISKS "/cache spares "
	    DISKS "/spare ");
	prints("zpool get -Ho value comment,feature@draid,feature@zstd_compress " NEW " | tr '\\n' ' '",
	    "made by ctest disabled active ");
	prints("zfs get -Ho value compression,mounted,encryptionroot " NEW " | tr '\\n' ' '", "zstd yes " NEW " ");
}

static void
test_import(struct rlibzfs *zfs)
{
	static const char *const dir = DISKS, *const feature = "draid";
	struct rlibzfs_export_pool_args exported = { .name = NEW };
	const struct rlibzfs_export_pool_args renamed = { .name = NEW "2" };
	const struct rlibzfs_new_prop comment = { .name = "comment", .text = "imported" };
	const struct rlibzfs_new_prop readonly = { .name = "readonly", .number = 1 };
	struct rlibzfs_importable_pools_args search = {
		.paths = &dir, .num_paths = 1, .pool_name = NEW, .vdev_names = { .full_path = true },
	};
	struct rlibzfs_import_pool_args args = { .new_name = NEW "2" };
	struct rlibzfs_importable_pools *list;
	const struct rlibzfs_importable_pool *pool;
	char *printed;
	uint64_t guid;

	CHECK(rlibzfs_export_pool(zfs, &exported) == -1);
	FAILED(RLIBZFS_E_POOL_MOUNTED, EBUSY);
	CHECK(rlibzfs_last_error()->num_failures == 1 && exists(zfs, NEW));
	SAME(rlibzfs_last_error()->failures[0].name, DISKS "/mnt");
	exported.unmount = true;
	WORKS(rlibzfs_export_pool(zfs, &exported) == 0);
	CHECK(!exists(zfs, NEW));
	pool = args.pool = only(zfs, &search, &list);
	SAME(pool->name, NEW);
	SAME(pool->config.name, NEW);
	CHECK(pool->health == RLIBZFS_HEALTH_ONLINE && pool->config.state == RLIBZFS_POOL_STATE_EXPORTED);
	CHECK(pool->config.vdev_tree.num_children == 2 && pool->config.num_spares == 1);
	SAME(pool->config.vdev_tree.children[0].name, "raidz1-0");
	SAME(pool->config.vdev_tree.children[1].name, DISKS "/log");
	guid = pool->guid;
	printed = output("zpool import -d " DISKS " | tr -s ' \\t\\n' ' '");
	CHECK(pool->status.action != NULL && strstr(printed, pool->status.action) != NULL);
	free(printed);

	args.props = &comment;
	args.features = &feature;
	args.num_props = args.num_features = 1;
	WORKS(rlibzfs_import_pool(zfs, &args) == 0);
	prints("zpool get -Ho value comment,feature@draid " NEW "2 | tr '\\n' ' '", "imported enabled ");
	prints("zfs get -Ho value mounted,keystatus " NEW "2 | tr '\\n' ' '", "no unavailable ");
	CHECK(rlibzfs_import_pool(zfs, &args) == -1);
	FAILED(RLIBZFS_E_IMPORT_EXISTS, EEXIST);
	CHECK(rlibzfs_importable_pools_read(list) == NULL && errno == 0);
	rlibzfs_importable_pools_close(list);
	free(output("cd " DISKS " && zpool set cachefile=" DISKS "/used " NEW "2 && cp used kept"));
	WORKS(rlibzfs_export_pool(zfs, &renamed) == 0);

	search = (struct rlibzfs_importable_pools_args){ .cache_file = DISKS "/kept", .pool_guid = guid };
	args = (struct rlibzfs_import_pool_args){
		.pool = only(zfs, &search, &list), .new_name = NEW, .temporary = true, .props = &readonly, .num_props = 1,
	};
	WORKS(rlibzfs_import_pool(zfs, &args) == 0);
	rlibzfs_importable_pools_close(list);
	prints("zpool get -Ho value readonly " NEW, "on");
	WORKS(rlibzfs_export_pool(zfs, &exported) == 0);

	list = rlibzfs_importable_pools(zfs, NULL);
	WORKS(list != NULL);
	rlibzfs_importable_pools_close(list);
}

/* A pool that another host seems to have imported, and one whose log device is gone. */
static void
test_force(struct rlibzfs *zfs)
{
	static const char *const dir = COPIES;
	const struct rlibzfs_importable_pools_args search = { .paths = &dir, .num_paths = 1 };
	const struct rlibzfs_export_pool_args exported = { .name = NEW "2" };
	struct rlibzfs_importable_pools *list;
	struct rlibzfs_import_pool_args args = { .pool = NULL };
	const struct rlibzfs_error *error = rlibzfs_last_error();

	CHECK(rlibzfs_import_pool(zfs, &args) == -1);
	FAILED(RLIBZFS_E_CALL_ARGUMENT, EINVAL);
	free(output("zpool import -d " DISKS " " NEW "2 && zpool sync " NEW "2 && mkdir " COPIES " && cp " DISKS
	    "/a " DISKS "/b " DISKS "/c " COPIES));
	WORKS(rlibzfs_export_pool(zfs, &exported) == 0);
	free(output("mv " DISKS " " DISKS ".away"));
	setenv("ZFS_HOSTID", "0x1234", 1);
	args.pool = only(zfs, &search, &list);
	CHECK(args.pool->status.status == RLIBZFS_POOL_STATUS_HOSTID_MISMATCH);
	CHECK(rlibzfs_import_pool(zfs, &args) == -1);
	FAILED(RLIBZFS_E_IMPORT_OTHER_HOST, EINVAL);
	args.force = true;
	CHECK(rlibzfs_import_pool(zfs, &args) == -1);
	FAILED(RLIBZFS_E_IMPORT_MISSING_LOG, ENXIO);
	error = rlibzfs_last_error();
	CHECK(error->num_failures == 1);
	SAME(error->failures[0].name, DISKS "/log");
	args.allow_missing_log = true;
	WORKS(rlibzfs_import_pool(zfs, &args) == 0);
	rlibzfs_importable_pools_close(list);
	unsetenv("ZFS_HOSTID");
	CHECK(exists(zfs, NEW "2"));
}

static void
test_destroy(struct rlibzfs *zfs)
{
	static const char *const dir = COPIES;
	const struct rlibzfs_destroy_pool_args args = { .name = NEW "2" };
	struct rlibzfs_importable_pools_args search = { .paths = &dir, .num_paths = 1 };
	struct rlibzfs_import_pool_args import = { .allow_missing_log = true };
	struct rlibzfs_importable_pools *list;

	WORKS(rlibzfs_destroy_pool(zfs, &args) == 0);
	CHECK(rlibzfs_destroy_pool(zfs, &args) == -1);
	FAILED(RLIBZFS_E_POOL_NOT_FOUND, ENOENT);
	list = rlibzfs_importable_pools(zfs, &search);
	WORKS(list != NULL);
	CHECK(rlibzfs_importable_pools_read(list) == NULL && errno == 0);
	rlibzfs_importable_pools_close(list);
	search.destroyed = true;
	import.pool = only(zfs, &search, &list);
	CHECK(import.pool->config.state == RLIBZFS_POOL_STATE_DESTROYED);
	WORKS(rlibzfs_import_pool(zfs, &import) == 0);
	rlibzfs_importable_pools_close(list);
	WORKS(rlibzfs_destroy_pool(zfs, &args) == 0);
	free(output("rm -r " COPIES " " DISKS ".away"));
}

void
test_importing(struct rlibzfs *zfs)
{
	test_create(zfs);
	test_import(zfs);
	test_force(zfs);
	test_destroy(zfs);
}
