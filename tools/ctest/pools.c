/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include <fcntl.h>
#include <unistd.h>

#include "ctest.h"

/* Each feature that zpool get prints has that state, and any other is one that the module lacks. */
static void
check_features(const struct rlibzfs_pool *pool, size_t expected)
{
	static const char *const states[] = { "disabled", "enabled", "active" };
	char *printed = output("zpool get -Hpo property,value all " POOL " | sed -n 's/^feature@//p'");
	size_t found = 0;

	for (size_t i = 0; i < pool->num_features; i++) {
		const struct rlibzfs_pool_feature_state *feature = &pool->features[i];
		char line[256];

		snprintf(line, sizeof(line), "%s\t%s", feature->name, states[feature->state]);
		if (has_line(printed, line))
			found++;
		else
			CHECK(feature->state == RLIBZFS_FEATURE_STATE_DISABLED);
	}
	CHECK(found == expected);
	free(printed);
}

/* Every property is as zpool get prints it. */
static void
test_props(struct rlibzfs *zfs)
{
	struct rlibzfs_pool_args args = { .name = POOL, .all_props = true, .want = RLIBZFS_POOL_CONFIG };
	struct rlibzfs_pool *pool;
	char *before, *after;

	/* The numbers move while the pool settles, so what is read must lie between two equal prints. */
	for (;;) {
		before = output("zpool get -Hpo property,value,source all " POOL);
		pool = rlibzfs_pool(zfs, &args);
		WORKS(pool != NULL);
		after = output("zpool get -Hpo property,value,source all " POOL);
		if (strcmp(before, after) == 0)
			break;
		free(before);
		free(after);
		rlibzfs_free(pool);
	}
	SAME(pool->name, POOL);
	CHECK(pool->mask == RLIBZFS_POOL_CONFIG && pool->errnum == 0 && pool->health == RLIBZFS_HEALTH_ONLINE);
	SAME(rlibzfs_health_name(pool->health), "ONLINE");
	CHECK(rlibzfs_health_name(RLIBZFS_HEALTH_NONE) == NULL && errno == 0);
	check_features(pool, compare_props(pool->props, before));
	free(before);
	free(after);
	rlibzfs_free(pool);
}

static void
check_vdev(const struct rlibzfs_vdev *vdev, const char *name, enum rlibzfs_vdev_class vdev_class, size_t num_children)
{
	SAME(vdev->name, name);
	CHECK(vdev->vdev_class == vdev_class && vdev->num_children == num_children);
	CHECK(vdev->stats != NULL && vdev->stats->state == RLIBZFS_VDEV_STATE_HEALTHY);
	CHECK(vdev->stats->health == RLIBZFS_HEALTH_ONLINE);
}

static uint64_t
sum(struct rlibzfs_histogram histogram)
{
	uint64_t all = 0;

	for (size_t i = 0; i < histogram.count; i++)
		all += histogram.items[i];
	return (all);
}

static void
test_vdevs(struct rlibzfs *zfs)
{
	struct rlibzfs_pool_args args = { .name = POOL, .want = RLIBZFS_POOL_STATUS | RLIBZFS_POOL_IO_STATS };
	struct rlibzfs_pool *pool = rlibzfs_pool(zfs, &args);
	const struct rlibzfs_pool_config *config;
	const struct rlibzfs_vdev *tops, *disk;

	WORKS(pool != NULL);
	CHECK(pool->mask == (RLIBZFS_POOL_CONFIG | RLIBZFS_POOL_STATUS | RLIBZFS_POOL_IO_STATS) && pool->props == NULL);
	config = pool->config;
	CHECK(config != NULL && config->state == RLIBZFS_POOL_STATE_ACTIVE && config->version == 5000);
	CHECK(config->vdev_tree.num_children == 4);
	tops = config->vdev_tree.children;
	check_vdev(&tops[0], "mirror-0", RLIBZFS_VDEV_CLASS_STORAGE, 2);
	check_vdev(&tops[0].children[1], FILES "/disk1", RLIBZFS_VDEV_CLASS_NONE, 0);
	check_vdev(&tops[1], FILES "/disk2", RLIBZFS_VDEV_CLASS_LOG, 0);
	check_vdev(&tops[2], "mirror-2", RLIBZFS_VDEV_CLASS_SPECIAL, 2);
	check_vdev(&tops[3], FILES "/disk5", RLIBZFS_VDEV_CLASS_DEDUP, 0);
	CHECK(config->num_spares == 1 && config->num_l2cache == 1);
	check_vdev(&config->spares[0], FILES "/disk6", RLIBZFS_VDEV_CLASS_SPARE, 0);
	check_vdev(&config->l2cache[0], FILES "/disk7", RLIBZFS_VDEV_CLASS_CACHE, 0);
	SAME(rlibzfs_vdev_class_name(tops[2].vdev_class), "special");
	SAME(rlibzfs_vdev_state_name(tops[2].stats->state), "ONLINE");
	disk = &tops[0].children[0];
	CHECK(disk->io_stats != NULL && sum(disk->io_stats->write_total_wait) > 0);
	CHECK(disk->stats->ops[2] > 0 && disk->stats->bytes[2] > 0);
	CHECK(pool->status != NULL && pool->status->status == RLIBZFS_POOL_STATUS_OK && pool->status->reason == NULL);
	rlibzfs_free(pool);
}

static void
test_status(struct rlibzfs *zfs)
{
	struct rlibzfs_pool_args args = { .name = POOL, .want = RLIBZFS_POOL_STATUS };
	struct rlibzfs_pool *pool;
	const struct rlibzfs_vdev *disk;
	const struct rlibzfs_scan_stats *scan;

	free(output("zpool scrub -w " POOL " && zpool offline " POOL " " FILES "/disk1"));
	pool = rlibzfs_pool(zfs, &args);
	WORKS(pool != NULL);
	CHECK(pool->health == RLIBZFS_HEALTH_DEGRADED && pool->status->status == RLIBZFS_POOL_STATUS_OFFLINE_DEV);
	SAME(rlibzfs_pool_status_name(pool->status->status), "ZPOOL_STATUS_OFFLINE_DEV");
	CHECK(strstr(pool->status->reason, "taken offline by the administrator") != NULL);
	CHECK(pool->status->action != NULL && !pool->status->is_suspended);
	disk = &pool->config->vdev_tree.children[0].children[1];
	CHECK(disk->offline && disk->stats->state == RLIBZFS_VDEV_STATE_OFFLINE);
	scan = pool->config->scan;
	CHECK(scan != NULL && scan->state == RLIBZFS_SCAN_STATE_FINISHED && scan->percent_done == -1);
	SAME(rlibzfs_scan_func_name(scan->func), "SCRUB");
	SAME(rlibzfs_scan_state_name(scan->state), "FINISHED");
	rlibzfs_free(pool);
	free(output("zpool online " POOL " " FILES "/disk1 && zpool wait -t resilver " POOL));
}

static void
test_lists(struct rlibzfs *zfs)
{
	struct rlibzfs_pools_args args = { .want = RLIBZFS_POOL_CONFIG };
	struct rlibzfs_pools *list = rlibzfs_pools(zfs, &args);
	struct rlibzfs_names *names = rlibzfs_pool_names(zfs);
	const struct rlibzfs_pool *pool;
	char *printed = output("zpool list -Ho name");
	bool exists = false, found = false;
	size_t count = 0;

	WORKS(list != NULL);
	while ((pool = rlibzfs_pools_read(list)) != NULL) {
		CHECK(has_line(printed, pool->name) && pool->config != NULL);
		found = found || strcmp(pool->name, POOL) == 0;
		count++;
	}
	WORKS(errno == 0);
	CHECK(found);
	rlibzfs_pools_close(list);
	WORKS(names != NULL);
	CHECK(names->count == count);
	while (count-- > 0)
		CHECK(has_line(printed, names->items[count]));
	rlibzfs_free(names);
	free(printed);
	WORKS(rlibzfs_pool_exists(zfs, POOL, &exists) == 0 && exists);
	WORKS(rlibzfs_pool_exists(zfs, POOL "x", &exists) == 0 && !exists);
}

static void
test_label(struct rlibzfs *zfs)
{
	struct rlibzfs_pool_args args = { .name = POOL, .want = RLIBZFS_POOL_CONFIG };
	struct rlibzfs_pool *pool = rlibzfs_pool(zfs, &args);
	const struct rlibzfs_vdev *mirror;
	struct rlibzfs_vdev_label *label;
	int disk = open(FILES "/disk0", O_RDONLY), spare = open(FILES "/disk6", O_RDONLY);
	int none = open(FILES, O_TMPFILE | O_RDWR, 0600);

	WORKS(pool != NULL);
	CHECK(disk != -1 && spare != -1 && none != -1);
	mirror = &pool->config->vdev_tree.children[0];
	label = rlibzfs_read_vdev_label(disk);
	WORKS(label != NULL);
	SAME(label->pool, POOL);
	CHECK(label->state == RLIBZFS_POOL_STATE_ACTIVE && label->copies == 4 && label->vdev_children == 4);
	CHECK(label->pool_guid == pool->config->guid && label->guid == mirror->children[0].guid);
	CHECK(label->vdev_tree != NULL && label->vdev_tree->guid == mirror->guid && label->path == NULL);
	SAME(label->vdev_tree->name, "mirror-0");
	SAME(label->vdev_tree->children[1].path, FILES "/disk1");
	rlibzfs_free(label);
	label = rlibzfs_read_vdev_label(spare);
	WORKS(label != NULL);
	CHECK(label->state == RLIBZFS_POOL_STATE_SPARE && label->pool == NULL && label->pool_guid == RLIBZFS_NONE);
	rlibzfs_free(label);
	CHECK(ftruncate(none, 128 << 20) == 0);
	CHECK(rlibzfs_read_vdev_label(none) == NULL && errno == 0);
	close(disk);
	close(spare);
	close(none);
	CHECK(rlibzfs_read_vdev_label(none) == NULL);
	FAILED(RLIBZFS_E_DEVICE_LABEL, EBADF);
	rlibzfs_free(pool);
}

static void
test_vdev_props(struct rlibzfs *zfs)
{
	struct rlibzfs_pool_args args = { .name = POOL, .want = RLIBZFS_POOL_CONFIG };
	struct rlibzfs_pool *pool = rlibzfs_pool(zfs, &args);
	struct rlibzfs_vdev_properties_args vdev = { .pool = POOL };
	struct rlibzfs_props *props;
	char *before, *after;

	WORKS(pool != NULL);
	vdev.guid = pool->config->vdev_tree.children[0].guid;
	for (;;) {
		before = output("zpool get -Hpo property,value,source all " POOL " mirror-0");
		props = rlibzfs_vdev_properties(zfs, &vdev);
		WORKS(props != NULL);
		after = output("zpool get -Hpo property,value,source all " POOL " mirror-0");
		if (strcmp(before, after) == 0)
			break;
		free(before);
		free(after);
		rlibzfs_free(props);
	}
	CHECK(compare_props(props, before) == 0);
	free(before);
	free(after);
	rlibzfs_free(props);
	rlibzfs_free(pool);
}

void
test_pools(struct rlibzfs *zfs)
{
	struct rlibzfs_pool_args args = { .name = POOL "x", .want = RLIBZFS_POOL_CONFIG };

	test_props(zfs);
	test_vdevs(zfs);
	test_status(zfs);
	test_lists(zfs);
	test_label(zfs);
	test_vdev_props(zfs);
	CHECK(rlibzfs_pool(zfs, &args) == NULL);
	FAILED(RLIBZFS_E_KERNEL_FAILED, ENOENT);
}
