/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include "ctest.h"

static bool
in_set(enum rlibzfs_property_set set, const char *name)
{
	size_t count = 0;
	const char *const *names = rlibzfs_property_set_names(set, &count);

	WORKS(names != NULL);
	for (size_t i = 0; i < count; i++) {
		if (strcmp(names[i], name) == 0)
			return (true);
	}
	return (false);
}

static void
test_descriptions(void)
{
	size_t count = 0;
	const struct rlibzfs_prop_desc *descs, *desc;

	descs = rlibzfs_property_descs(RLIBZFS_PROPERTY_CLASS_RESOURCE, &count);
	WORKS(descs != NULL && count > 80);
	SAME(descs[0].name, "type");
	desc = rlibzfs_property_desc(RLIBZFS_PROPERTY_CLASS_RESOURCE, "compression");
	WORKS(desc != NULL);
	SAME(desc->name, "compression");
	CHECK(desc->prop_type == RLIBZFS_PROPERTY_TYPE_INDEX);
	CHECK(desc->attr == RLIBZFS_PROPERTY_ATTR_INHERIT);
	CHECK(desc->types == (RLIBZFS_TYPE_FILESYSTEM | RLIBZFS_TYPE_VOLUME));
	SAME(desc->values[0].name, "on");
	CHECK(rlibzfs_property_desc(RLIBZFS_PROPERTY_CLASS_POOL, "compression") == NULL);
	FAILED(RLIBZFS_E_PROPERTY_UNKNOWN, EINVAL);
	SAME(rlibzfs_last_error()->subject, "compression");
	CHECK(rlibzfs_property_descs((enum rlibzfs_property_class)9, NULL) == NULL);
	FAILED(RLIBZFS_E_CALL_ARGUMENT, EINVAL);
	SAME(rlibzfs_last_error()->text, "argument of is 9, which it cannot be");
}

static void
test_sets(void)
{
	CHECK(in_set(RLIBZFS_SET_FILESYSTEM, "mountpoint") && !in_set(RLIBZFS_SET_FILESYSTEM, "volsize"));
	CHECK(in_set(RLIBZFS_SET_VOLUME, "volsize") && !in_set(RLIBZFS_SET_VOLUME, "mountpoint"));
	CHECK(in_set(RLIBZFS_SET_ENCRYPTION, "keystatus") && in_set(RLIBZFS_SET_SPACE, "used"));
	CHECK(in_set(RLIBZFS_SET_POOL, "autotrim") && !in_set(RLIBZFS_SET_POOL, "guid"));
	CHECK(in_set(RLIBZFS_SET_POOL_READONLY, "guid"));
}

static void
test_features(void)
{
	size_t count = 0;
	const struct rlibzfs_feature_desc *features = rlibzfs_features(&count);
	const struct rlibzfs_feature_desc *found = NULL;

	WORKS(features != NULL);
	for (size_t i = 0; i < count; i++) {
		if (strcmp(features[i].name, "bookmark_v2") == 0)
			found = &features[i];
	}
	CHECK(found != NULL && found->num_depends == 2);
	SAME(found->guid, "com.datto:bookmark_v2");
	SAME(found->depends[0], "extensible_dataset");
	SAME(found->depends[1], "bookmarks");
}

static void
test_names(void)
{
	SAME(rlibzfs_type_name(RLIBZFS_TYPE_VOLUME), "volume");
	errno = EIO;
	CHECK(rlibzfs_type_name(RLIBZFS_TYPE_POOL) == NULL && errno == 0);
	SAME(rlibzfs_user_quota_prefix(RLIBZFS_USER_QUOTA), "userquota@");
	WORKS(rlibzfs_check_pool_name("tank") == 0);
	CHECK(rlibzfs_check_pool_name("mirror") == -1);
	FAILED(RLIBZFS_E_POOL_BAD_NAME, EINVAL);
	WORKS(rlibzfs_check_resource_name("tank/a@b", RLIBZFS_TYPE_SNAPSHOT) == 0);
	CHECK(rlibzfs_check_resource_name("tank/a@b", RLIBZFS_TYPE_FILESYSTEM) == -1);
	FAILED(RLIBZFS_E_RESOURCE_BAD_NAME, EINVAL);
	CHECK(rlibzfs_check_resource_name(NULL, RLIBZFS_TYPE_FILESYSTEM) == -1);
	FAILED(RLIBZFS_E_CALL_ARGUMENT, EINVAL);
}

void
test_tables(void)
{
	CHECK(rlibzfs_last_error()->code == RLIBZFS_E_NONE);
	test_descriptions();
	test_sets();
	test_features();
	test_names();
}
