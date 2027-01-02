/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include "ctest.h"

#define TOP POOL "/top"

/* Ends the program unless zfs get prints that value and source. */
static void
prop_is(const char *resource, const char *property, const char *expected)
{
	char *printed = output("zfs get -Hpo value,source %s %s | tr '\\t' ' '", property, resource);

	SAME(printed, expected);
	free(printed);
}

static bool
exists(struct rlibzfs *zfs, const char *name)
{
	bool exists = false;

	WORKS(rlibzfs_resource_exists(zfs, name, &exists) == 0);
	return (exists);
}

/* Ends the program unless the names are the lines of the text, in any order, and frees them. */
static void
names_are(struct rlibzfs_names *names, size_t count, const char *lines)
{
	CHECK(names != NULL && names->count == count);
	for (size_t i = 0; i < count; i++)
		CHECK(has_line(lines, names->items[i]));
	rlibzfs_free(names);
}

/* Ends the program unless the last call failed for that one item. */
static void
failed_item(const char *name, int errnum)
{
	const struct rlibzfs_error *error = rlibzfs_last_error();

	CHECK(error->num_failures == 1);
	SAME(error->failures[0].name, name);
	CHECK(error->failures[0].errnum == errnum);
}

static void
test_create(struct rlibzfs *zfs)
{
	const struct rlibzfs_new_prop props[] = {
		{ .name = "compression", .text = "zstd" },
		{ .name = "recordsize", .number = 65536 },
		{ .name = "org.example:mine", .text = "a b" },
	};
	const struct rlibzfs_new_prop unreachable = { .name = "mountpoint", .text = "/proc/ctest" };
	struct rlibzfs_create_resource_args args = {
		.name = TOP "/a", .kind = RLIBZFS_TYPE_FILESYSTEM, .props = props, .num_props = 3,
	};

	CHECK(rlibzfs_create_resource(zfs, &args) == -1);
	FAILED(RLIBZFS_E_RESOURCE_NO_PARENT, ENOENT);
	failed_item(TOP, 0);
	CHECK(!rlibzfs_last_error()->change_applied);
	args.parents = args.mount = true;
	WORKS(rlibzfs_create_resource(zfs, &args) == 0);
	prop_is(TOP "/a", "compression", "zstd local");
	prop_is(TOP "/a", "recordsize", "65536 local");
	prop_is(TOP "/a", "org.example:mine", "a b local");
	prop_is(TOP "/a", "mounted", "yes -");

	args = (struct rlibzfs_create_resource_args){ .name = TOP "/v", .kind = RLIBZFS_TYPE_VOLUME, .size = 16 << 20 };
	WORKS(rlibzfs_create_resource(zfs, &args) == 0);
	prop_is(TOP "/v", "volsize", "16777216 local");

	args = (struct rlibzfs_create_resource_args){
		.name = TOP "/stuck", .kind = RLIBZFS_TYPE_FILESYSTEM, .props = &unreachable, .num_props = 1, .mount = true,
	};
	CHECK(rlibzfs_create_resource(zfs, &args) == -1);
	CHECK(rlibzfs_last_error()->code == RLIBZFS_E_MOUNT_NOT_MOUNTED && rlibzfs_last_error()->change_applied);
	SAME(rlibzfs_last_error()->subject, TOP "/stuck");
	CHECK(exists(zfs, TOP "/stuck"));
}

static void
test_set(struct rlibzfs *zfs)
{
	const struct rlibzfs_new_prop props[] = {
		{ .name = "quota", .number = 1 },
		{ .name = "checksum", .text = "sha256" },
	};
	const struct rlibzfs_new_prop moved = { .name = "mountpoint", .text = MOUNTED_AT "/moved" };
	const struct rlibzfs_new_prop readonly = { .name = "used", .number = 1 };
	struct rlibzfs_set_resource_properties_args args = { .resource = TOP "/a", .props = props, .num_props = 2 };
	struct rlibzfs_inherit_resource_property_args inherit = { .resource = TOP "/a", .property = "checksum" };

	CHECK(rlibzfs_set_resource_properties(zfs, &args) == -1);
	FAILED(RLIBZFS_E_KERNEL_ITEMS_FAILED, ENOSPC);
	failed_item("quota", ENOSPC);
	prop_is(TOP "/a", "checksum", "sha256 local");
	WORKS(rlibzfs_inherit_resource_property(zfs, &inherit) == 0);
	prop_is(TOP "/a", "checksum", "on default");

	args.props = &readonly;
	args.num_props = 1;
	CHECK(rlibzfs_set_resource_properties(zfs, &args) == -1);
	FAILED(RLIBZFS_E_PROPERTY_READONLY, EINVAL);
	SAME(rlibzfs_last_error()->subject, "used");

	args.props = &moved;
	WORKS(rlibzfs_set_resource_properties(zfs, &args) == 0);
	free(output("mountpoint -q " MOUNTED_AT "/moved"));
	inherit.property = "mountpoint";
	WORKS(rlibzfs_inherit_resource_property(zfs, &inherit) == 0);
	free(output("mountpoint -q " MOUNTED_AT "/top/a"));
}

static void
test_snapshots(struct rlibzfs *zfs)
{
	const struct rlibzfs_new_prop note = { .name = "org.example:note", .text = "kept" };
	const char *const exclude[] = { TOP "/stuck" };
	const char *const both[] = { TOP "/a@one", TOP "/v@one" };
	struct rlibzfs_create_snapshots_args create = {
		.snapshots = {
			.select = RLIBZFS_SNAPSHOT_SELECT_TREE,
			.resource = TOP, .name = "one", .exclude = exclude, .num_exclude = 1,
		},
		.user_props = &note, .num_user_props = 1,
	};
	struct rlibzfs_rename_snapshot_args rename = { .snapshot = TOP "/a@one", .to = TOP "/a@two" };
	struct rlibzfs_destroy_snapshots_args destroy = { .snapshots = { .names = both, .num_names = 2 } };
	struct rlibzfs_names *created;

	WORKS(rlibzfs_create_snapshots(zfs, &create, &created) == 0);
	names_are(created, 3, TOP "@one\n" TOP "/a@one\n" TOP "/v@one");
	prop_is(TOP "/a@one", "org.example:note", "kept local");
	create.snapshots = (struct rlibzfs_snapshot_selection){ .names = both, .num_names = 1 };
	CHECK(rlibzfs_create_snapshots(zfs, &create, &created) == -1);
	FAILED(RLIBZFS_E_KERNEL_ITEMS_FAILED, EEXIST);
	failed_item(TOP "/a@one", EEXIST);
	CHECK(created == NULL);

	WORKS(rlibzfs_rename_snapshot(zfs, &rename) == 0);
	CHECK(exists(zfs, TOP "/a@two") && !exists(zfs, TOP "/a@one"));
	WORKS(rlibzfs_destroy_snapshots(zfs, &destroy) == 0);
	CHECK(!exists(zfs, TOP "/v@one") && exists(zfs, TOP "@one"));
}

static size_t
holds_of(struct rlibzfs *zfs, const char *snapshot)
{
	struct rlibzfs_holds *holds = rlibzfs_snapshot_holds(zfs, snapshot);
	size_t count;

	WORKS(holds != NULL);
	count = holds->count;
	rlibzfs_free(holds);
	return (count);
}

static void
test_holds(struct rlibzfs *zfs)
{
	const char *const names[] = { TOP "/a@two", TOP "/a@none" };
	const struct rlibzfs_snapshot_selection snapshots = { .names = names, .num_names = 2 };
	struct rlibzfs_hold_snapshots_args hold = { .snapshots = snapshots, .tag = "keep" };
	struct rlibzfs_release_holds_args release = { .snapshots = { .names = names, .num_names = 1 }, .tag = "none" };
	struct rlibzfs_destroy_snapshots_args destroy = { .snapshots = snapshots };
	struct rlibzfs_temporary_holds *temporary;
	struct rlibzfs_names *skipped;

	WORKS(rlibzfs_hold_snapshots(zfs, &hold, &skipped) == 0);
	names_are(skipped, 1, TOP "/a@none");
	CHECK(rlibzfs_destroy_snapshots(zfs, &destroy) == -1);
	FAILED(RLIBZFS_E_KERNEL_ITEMS_FAILED, EBUSY);
	failed_item(TOP "/a@two", EBUSY);

	hold.tag = "passing";
	temporary = rlibzfs_hold_snapshots_temporarily(zfs, &hold);
	WORKS(temporary != NULL && temporary->num_skipped == 1);
	SAME(temporary->skipped[0], TOP "/a@none");
	CHECK(holds_of(zfs, TOP "/a@two") == 2);
	rlibzfs_free(temporary);
	CHECK(holds_of(zfs, TOP "/a@two") == 1);

	CHECK(rlibzfs_release_holds(zfs, &release) == -1);
	FAILED(RLIBZFS_E_RESOURCE_NO_SUCH_HOLD, ESRCH);
	release.tag = NULL;
	WORKS(rlibzfs_release_holds(zfs, &release) == 0);
	CHECK(holds_of(zfs, TOP "/a@two") == 0);
}

static void
test_clones(struct rlibzfs *zfs)
{
	const struct rlibzfs_new_prop atime = { .name = "atime", .text = "off" };
	struct rlibzfs_clone_snapshot_args clone = {
		.snapshot = TOP "/a@two", .target = TOP "/clone", .props = &atime, .num_props = 1, .mount = true,
	};
	const char *const later[] = { TOP "/clone@later" };
	struct rlibzfs_create_snapshots_args create = { .snapshots = { .names = later, .num_names = 1 } };
	struct rlibzfs_rollback_resource_args rollback = { .snapshot = TOP "/clone@two" };
	struct rlibzfs_rename_resource_args rename = { .resource = TOP "/clone", .to = TOP "/deep/clone" };

	WORKS(rlibzfs_clone_snapshot(zfs, &clone) == 0);
	prop_is(TOP "/clone", "origin", TOP "/a@two -");
	prop_is(TOP "/clone", "atime", "off local");
	prop_is(TOP "/clone", "mounted", "yes -");
	WORKS(rlibzfs_promote_clone(zfs, TOP "/clone") == 0);
	prop_is(TOP "/a", "origin", TOP "/clone@two -");
	CHECK(rlibzfs_promote_clone(zfs, TOP "/clone") == -1);
	FAILED(RLIBZFS_E_KERNEL_FAILED, EINVAL);

	WORKS(rlibzfs_create_snapshots(zfs, &create, NULL) == 0);
	CHECK(rlibzfs_rollback_resource(zfs, &rollback) == -1);
	FAILED(RLIBZFS_E_KERNEL_FAILED, EEXIST);
	rollback.destroy_newer = true;
	WORKS(rlibzfs_rollback_resource(zfs, &rollback) == 0);
	CHECK(!exists(zfs, later[0]));

	CHECK(rlibzfs_rename_resource(zfs, &rename) == -1);
	FAILED(RLIBZFS_E_RESOURCE_NO_PARENT, ENOENT);
	rename.parents = true;
	WORKS(rlibzfs_rename_resource(zfs, &rename) == 0);
	free(output("mountpoint -q " MOUNTED_AT "/top/deep/clone"));
}

static void
test_mounts(struct rlibzfs *zfs)
{
	struct rlibzfs_unmount_resource_args unmount = { .resource = TOP "/deep", .recursive = true };
	struct rlibzfs_mount_resource_args mount = { .resource = TOP "/deep/clone" };
	struct rlibzfs_names *names;

	WORKS(rlibzfs_unmount_resource(zfs, &unmount, &names) == 0);
	CHECK(names->count == 2);
	SAME(names->items[0], TOP "/deep/clone");
	SAME(names->items[1], TOP "/deep");
	rlibzfs_free(names);
	mount.options.readonly = RLIBZFS_YES;
	mount.options.exec = RLIBZFS_NO;
	mount.options.xattr = RLIBZFS_MOUNT_XATTR_OFF;
	WORKS(rlibzfs_mount_resource(zfs, &mount, &names) == 0);
	names_are(names, 1, TOP "/deep/clone");
	prop_is(TOP "/deep/clone", "readonly", "on temporary");
	prop_is(TOP "/deep/clone", "exec", "off temporary");
	prop_is(TOP "/deep/clone", "xattr", "off temporary");
	WORKS(rlibzfs_mount_resource(zfs, &mount, &names) == 0);
	names_are(names, 0, "");
	mount.resource = TOP "/stuck";
	CHECK(rlibzfs_mount_resource(zfs, &mount, &names) == -1 && names == NULL);
	CHECK(rlibzfs_last_error()->code == RLIBZFS_E_MOUNT_FAILED);
}

static void
test_quotas(struct rlibzfs *zfs)
{
	const struct rlibzfs_user_quota quotas[] = {
		{ .quota_type = RLIBZFS_USER_QUOTA, .xid = 1000, .value = 1 << 20 },
		{ .quota_type = RLIBZFS_GROUP_OBJ_QUOTA, .xid = 100, .value = 50 },
		{ .quota_type = RLIBZFS_USER_USED, .xid = 1000, .value = 1 },
	};
	struct rlibzfs_set_user_quotas_args args = { .resource = TOP "/a", .quotas = quotas, .num_quotas = 2 };

	WORKS(rlibzfs_set_user_quotas(zfs, &args) == 0);
	prop_is(TOP "/a", "userquota@1000", "1048576 local");
	prop_is(TOP "/a", "groupobjquota@100", "50 local");
	args.num_quotas = 3;
	CHECK(rlibzfs_set_user_quotas(zfs, &args) == -1);
	FAILED(RLIBZFS_E_PROPERTY_READONLY, EINVAL);
	SAME(rlibzfs_last_error()->subject, "userused@1000");
}

static void
test_destroy(struct rlibzfs *zfs)
{
	const char *const names[] = { TOP "/deep/clone@two" };
	struct rlibzfs_hold_snapshots_args hold = { .snapshots = { .names = names, .num_names = 1 }, .tag = "keep" };
	struct rlibzfs_destroy_resource_args args = { .resource = TOP };
	const struct rlibzfs_failure *left;

	CHECK(rlibzfs_destroy_resource(zfs, &args) == -1);
	FAILED(RLIBZFS_E_RESOURCE_HAS_DEPENDENTS, EEXIST);
	CHECK(rlibzfs_last_error()->num_failures > 0 && exists(zfs, TOP "/v"));
	args.recursive = true;
	CHECK(rlibzfs_destroy_resource(zfs, &args) == -1);
	FAILED(RLIBZFS_E_RESOURCE_MOUNTED, EBUSY);
	CHECK(rlibzfs_last_error()->num_failures > 0 && exists(zfs, TOP "/v"));

	free(output("udevadm settle"));
	WORKS(rlibzfs_hold_snapshots(zfs, &hold, NULL) == 0);
	args.unmount = true;
	CHECK(rlibzfs_destroy_resource(zfs, &args) == -1);
	FAILED(RLIBZFS_E_RESOURCE_NOT_DESTROYED, EBUSY);
	left = rlibzfs_last_error()->failures;
	for (size_t i = 0; i < rlibzfs_last_error()->num_failures; i++, left++) {
		if (left->root_cause)
			break;
	}
	SAME(left->name, names[0]);
	CHECK(left->kind == RLIBZFS_TYPE_SNAPSHOT && left->num_holds == 1);
	SAME(left->holds[0], "keep");
	CHECK(!exists(zfs, TOP "/v") && exists(zfs, TOP "/deep/clone"));

	args.release_holds = true;
	WORKS(rlibzfs_destroy_resource(zfs, &args) == 0);
	CHECK(!exists(zfs, TOP));
}

void
test_changing(struct rlibzfs *zfs)
{
	test_create(zfs);
	test_set(zfs);
	test_snapshots(zfs);
	test_holds(zfs);
	test_clones(zfs);
	test_mounts(zfs);
	test_quotas(zfs);
	test_destroy(zfs);
}
