/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include "ctest.h"

static void
test_version(struct rlibzfs *zfs)
{
	const struct rlibzfs_module_version *version = rlibzfs_version(zfs);
	char *loaded = output("cat /sys/module/zfs/version");
	char text[256];

	WORKS(version != NULL);
	snprintf(text, sizeof(text), "%" PRIu32 ".%" PRIu32 ".%" PRIu32 "-%s", version->major, version->minor,
	    version->patch, version->release);
	SAME(text, loaded);
	free(loaded);
}

static void
test_prefix(void)
{
	struct rlibzfs_open_args args = { .history_prefix = "ctest: " };
	struct rlibzfs *zfs = rlibzfs_open(&args);

	WORKS(zfs != NULL);
	SAME(rlibzfs_history_prefix(zfs), "ctest: ");
	rlibzfs_close(zfs);
	args = (struct rlibzfs_open_args){ .no_history = true };
	zfs = rlibzfs_open(&args);
	WORKS(zfs != NULL);
	errno = EIO;
	CHECK(rlibzfs_history_prefix(zfs) == NULL && errno == 0);
	rlibzfs_close(zfs);
}

static void
test_features(struct rlibzfs *zfs)
{
	struct rlibzfs_pool_features *features = rlibzfs_supported_pool_features(zfs);
	char *known = output("ls /sys/module/zfs/features.pool | wc -l");
	bool found = false;

	WORKS(features != NULL);
	CHECK(features->count == strtoul(known, NULL, 10));
	for (size_t i = 0; i < features->count; i++) {
		const struct rlibzfs_pool_feature *feature = &features->items[i];

		if (strcmp(feature->name, "async_destroy") == 0) {
			found = feature->readonly_compatible && !feature->required_for_mos;
			SAME(feature->guid, "com.delphix:async_destroy");
		}
	}
	CHECK(found);
	free(known);
	rlibzfs_free(features);
}

static void
test_properties(struct rlibzfs *zfs)
{
	struct rlibzfs_property_infos *infos = rlibzfs_supported_properties(zfs, RLIBZFS_PROPERTY_CLASS_RESOURCE);
	bool found = false;

	WORKS(infos != NULL);
	for (size_t i = 0; i < infos->count; i++) {
		const struct rlibzfs_property_info *info = &infos->items[i];

		if (strcmp(info->name, "volsize") == 0) {
			found = info->prop_type == RLIBZFS_PROPERTY_TYPE_NUMBER && info->num_datasets > 0;
			SAME(info->datasets[info->num_datasets - 1], "volume");
		}
	}
	CHECK(found);
	rlibzfs_free(infos);
}

void
test_handle(struct rlibzfs *zfs)
{
	test_version(zfs);
	test_prefix();
	test_features(zfs);
	test_properties(zfs);
}
