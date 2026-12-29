/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include "ctest.h"

/* The text up to the separator, which it replaces with a NUL. */
static char *
part(char **rest, char separator)
{
	char *start = *rest, *end = strchr(start, separator);

	if (end == NULL) {
		*rest = start + strlen(start);
		return (start);
	}
	*end = '\0';
	*rest = end + 1;
	return (start);
}

static size_t
lines(const char *text)
{
	size_t count = *text != '\0';

	for (; *text != '\0'; text++)
		count += *text == '\n';
	return (count);
}

bool
has_line(const char *text, const char *line)
{
	size_t length = strlen(line);

	for (const char *at = text; (at = strstr(at, line)) != NULL; at++) {
		if ((at == text || at[-1] == '\n') && (at[length] == '\n' || at[length] == '\0'))
			return (true);
	}
	return (false);
}

static void
check_value(const struct rlibzfs_prop *prop, const char *value)
{
	char text[64];

	/* What the tools print for a number that they do not show, and for the largest. */
	if (prop->value_type != RLIBZFS_VALUE_TYPE_STRING && strcmp(value, "-") == 0)
		return;
	if (prop->value_type == RLIBZFS_VALUE_TYPE_NUMBER && (strcmp(value, "none") == 0 || strcmp(value, "auto") == 0))
		value = "18446744073709551615";
	switch (prop->value_type) {
	case RLIBZFS_VALUE_TYPE_NUMBER:
		/* The state of the root vdev. */
		if (strcmp(prop->name, "health") == 0) {
			SAME(rlibzfs_vdev_state_name(prop->number), value);
			break;
		}
		if (strchr(value, '.') != NULL)
			snprintf(text, sizeof(text), "%" PRIu64 ".%02" PRIu64, prop->number / 100, prop->number % 100);
		else
			snprintf(text, sizeof(text), "%" PRIu64 "%s", prop->number, strchr(value, '%') ? "%" : "");
		SAME(text, value);
		break;
	case RLIBZFS_VALUE_TYPE_INDEX:
		/* zfs prints words of its own for this one. */
		if (strcmp(prop->name, "mounted") == 0)
			value = strcmp(value, "yes") == 0 ? "on" : "off";
		SAME(prop->text, value);
		break;
	case RLIBZFS_VALUE_TYPE_STRING:
		SAME(prop->text, value);
		break;
	case RLIBZFS_VALUE_TYPE_NAMES:
	case RLIBZFS_VALUE_TYPE_GUIDS:
		CHECK(!"a list among the properties of a filesystem or volume");
	}
}

static void
check_source(const struct rlibzfs_prop *prop, const char *source)
{
	static const char inherited[] = "inherited from ";

	switch (prop->source) {
	case RLIBZFS_SOURCE_NONE:
		SAME(source, "-");
		break;
	case RLIBZFS_SOURCE_DEFAULT:
		SAME(source, "default");
		break;
	case RLIBZFS_SOURCE_TEMPORARY:
		SAME(source, "temporary");
		break;
	case RLIBZFS_SOURCE_LOCAL:
		SAME(source, "local");
		break;
	case RLIBZFS_SOURCE_INHERITED:
		CHECK(strncmp(source, inherited, strlen(inherited)) == 0);
		SAME(prop->source_name, source + strlen(inherited));
		return;
	case RLIBZFS_SOURCE_RECEIVED:
		SAME(source, "received");
		break;
	}
	CHECK(prop->source_name == NULL);
}

size_t
compare_props(const struct rlibzfs_props *props, const char *printed)
{
	char *copy = strdup(printed), *rest = copy;
	size_t compared = 0, features = 0;

	CHECK(copy != NULL);
	while (*rest != '\0') {
		char *line = part(&rest, '\n');
		const char *property = part(&line, '\t');
		const char *value = part(&line, '\t');
		const struct rlibzfs_prop *prop = rlibzfs_find_prop(props, property);

		if (prop == NULL && strncmp(property, "feature@", 8) == 0) {
			features++;
			continue;
		}
		if (prop == NULL && strcmp(value, "-") == 0)
			continue;
		if (prop == NULL) {
			fprintf(stderr, "no property %s\n", property);
			exit(1);
		}
		compared++;
		check_value(prop, value);
		check_source(prop, line);
	}
	/* zpool prints nothing for a value without a name, such as the autosit of a mirror. */
	for (size_t i = 0; i < props->count; i++)
		compared += props->items[i].value_type == RLIBZFS_VALUE_TYPE_INDEX && props->items[i].text == NULL;
	CHECK(props->count == compared);
	free(copy);
	return (features);
}

/* Every property has the value and source that zfs get prints. */
static void
test_props(struct rlibzfs *zfs, const char *name)
{
	struct rlibzfs_resource_args args = { .name = name, .all_props = true, .want = RLIBZFS_RESOURCE_USER_PROPS };
	struct rlibzfs_resource *res = rlibzfs_resource(zfs, &args);
	char *printed = output("zfs get -Hpo property,value,source all %s", name);

	WORKS(res != NULL);
	SAME(res->name, name);
	SAME(res->pool_name, POOL);
	CHECK(compare_props(&res->props, printed) == 0);
	free(printed);
	rlibzfs_free(res);
}

/* Reads a listing to its end and returns how many of its items the lines of the text name. */
static size_t
read_all(struct rlibzfs_resources *list, const char *names)
{
	const struct rlibzfs_resource *res;
	size_t found = 0;

	WORKS(list != NULL);
	while ((res = rlibzfs_resources_read(list)) != NULL)
		found += has_line(names, res->name);
	WORKS(errno == 0);
	rlibzfs_resources_close(list);
	return (found);
}

static void
test_listings(struct rlibzfs *zfs)
{
	struct rlibzfs_walk_resources_args walk = { .root = POOL, .snapshots = true };
	struct rlibzfs_child_resources_args children = { .parent = POOL };
	struct rlibzfs_snapshots_args snapshots = {
		.resource = POOL "/a",
		.order = RLIBZFS_SNAPSHOT_ORDER_CREATE_TXG,
	};
	struct rlibzfs_resources *list;
	const struct rlibzfs_resource *res;
	struct rlibzfs *other;
	char *names = output("zfs list -Hr -t filesystem,volume,snapshot -o name " POOL);

	CHECK(read_all(rlibzfs_walk_resources(zfs, &walk), names) == lines(names));
	free(names);
	CHECK(read_all(rlibzfs_child_resources(zfs, &children), POOL "/a\n" POOL "/v") == 2);
	CHECK(read_all(rlibzfs_root_filesystems(zfs, NULL), POOL) == 1);

	other = rlibzfs_open(NULL);
	WORKS(other != NULL);
	list = rlibzfs_snapshots(other, &snapshots);
	WORKS(list != NULL);
	rlibzfs_close(other);
	res = rlibzfs_resources_read(list);
	WORKS(res != NULL);
	SAME(res->name, POOL "/a@z-first");
	CHECK(res->kind == RLIBZFS_TYPE_SNAPSHOT && res->stats.is_snapshot);
	res = rlibzfs_resources_read(list);
	WORKS(res != NULL);
	SAME(res->name, POOL "/a@second");
	CHECK(rlibzfs_resources_read(list) == NULL && errno == 0);
	CHECK(rlibzfs_resources_read(list) == NULL && errno == 0);
	rlibzfs_resources_close(list);
	rlibzfs_resources_close(NULL);

	children.parent = POOL "/none";
	list = rlibzfs_child_resources(zfs, &children);
	WORKS(list != NULL);
	CHECK(rlibzfs_resources_read(list) == NULL);
	FAILED(RLIBZFS_E_KERNEL_FAILED, ENOENT);
	rlibzfs_resources_close(list);
}

static void
test_mount_point(struct rlibzfs *zfs)
{
	struct rlibzfs_resource_args args = { .name = POOL "/a", .want = RLIBZFS_RESOURCE_MOUNT_POINT };
	struct rlibzfs_resource *res = rlibzfs_resource(zfs, &args);
	bool exists = false;

	WORKS(res != NULL);
	CHECK(res->mask == RLIBZFS_RESOURCE_MOUNT_POINT && res->props.count == 0);
	SAME(res->mount_point, MOUNTED_AT "/a");
	rlibzfs_free(res);

	WORKS(rlibzfs_resource_exists(zfs, POOL "/a", &exists) == 0 && exists);
	WORKS(rlibzfs_resource_exists(zfs, POOL "/none", &exists) == 0 && !exists);
	args.name = POOL "/none";
	CHECK(rlibzfs_resource(zfs, &args) == NULL);
	FAILED(RLIBZFS_E_KERNEL_FAILED, ENOENT);
}

static void
test_snapshots(struct rlibzfs *zfs)
{
	struct rlibzfs_bookmarks *bookmarks = rlibzfs_bookmarks(zfs, POOL "/a");
	struct rlibzfs_bookmark *bookmark = rlibzfs_bookmark(zfs, POOL "/a#mark");
	struct rlibzfs_holds *holds = rlibzfs_snapshot_holds(zfs, POOL "/a@z-first");
	struct rlibzfs_space space = { 0 };
	char *guid = output("zfs get -Hpo value guid " POOL "/a@z-first");
	char *written = output("zfs get -Hpo value written@z-first " POOL "/a");
	char *freed = output("zfs destroy -nvp " POOL "/a@z-first%%second | awk '/^reclaim/ { print $2 }'");

	WORKS(bookmarks != NULL && bookmarks->count == 1);
	SAME(bookmarks->items[0].name, POOL "/a#mark");
	WORKS(bookmark != NULL);
	CHECK(bookmark->guid == strtoull(guid, NULL, 10) && bookmark->guid == bookmarks->items[0].guid);
	CHECK(bookmark->redact_snaps == NULL && bookmark->redact_complete == RLIBZFS_UNSET);
	WORKS(holds != NULL && holds->count == 1);
	SAME(holds->items[0].tag, "keep");
	CHECK(holds->items[0].time > 0);
	WORKS(rlibzfs_space_written_since(zfs, POOL "/a", POOL "/a@z-first", &space) == 0);
	CHECK(space.used == strtoull(written, NULL, 10));
	WORKS(rlibzfs_space_freed_by_destroying(zfs, POOL "/a@z-first", POOL "/a@second", &space) == 0);
	CHECK(space.used == strtoull(freed, NULL, 10) && space.uncompressed >= 1048576);
	free(guid);
	free(written);
	free(freed);
	rlibzfs_free(bookmarks);
	rlibzfs_free(bookmark);
	rlibzfs_free(holds);
}

static void
test_user_space(struct rlibzfs *zfs)
{
	struct rlibzfs_user_space_args args = { .resource = POOL "/a", .quota_type = RLIBZFS_USER_QUOTA };
	struct rlibzfs_user_spaces *list = rlibzfs_user_space(zfs, &args);
	struct rlibzfs_user_spaces *again = rlibzfs_user_space(zfs, &args);
	struct rlibzfs_user_quota_args alone = { .resource = args.resource, .quota_type = args.quota_type, .xid = 1234 };
	const struct rlibzfs_user_space *one, *many;
	uint64_t limit = 0;
	size_t count = 0;

	WORKS(list != NULL && again != NULL);
	many = rlibzfs_user_spaces_read_many(again, &count);
	WORKS(many != NULL && count == 2);
	for (size_t i = 0; i < count; i++) {
		one = rlibzfs_user_spaces_read(list);
		WORKS(one != NULL);
		SAME(one->domain, "");
		SAME(many[i].domain, "");
		CHECK(one->xid == many[i].xid && one->value == many[i].value);
		CHECK(one->value == (one->xid == 1234 ? 5678592 : 8192));
	}
	CHECK(many[0].xid + many[1].xid == 1234 + 4321);
	CHECK(rlibzfs_user_spaces_read(list) == NULL && errno == 0);
	CHECK(rlibzfs_user_spaces_read_many(again, &count) == NULL && errno == 0 && count == 0);
	rlibzfs_user_spaces_close(list);
	rlibzfs_user_spaces_close(again);
	WORKS(rlibzfs_user_quota(zfs, &alone, &limit) == 0 && limit == 5678592);
	args.quota_type = 0;
	CHECK(rlibzfs_user_space(zfs, &args) == NULL);
	FAILED(RLIBZFS_E_CALL_ARGUMENT, EINVAL);
	SAME(rlibzfs_last_error()->subject, "quota_type");
}

void
test_reading(struct rlibzfs *zfs)
{
	free(output("zfs create -o org.example:mine=yes -o userquota@1234=5678592 -o userquota@4321=8192"
	    " -o quota=100M " POOL "/a &&"
	    " zfs create " POOL "/a/b && zfs create -s -V 16M " POOL "/v &&"
	    " zfs snapshot " POOL "/a@z-first && zfs hold keep " POOL "/a@z-first &&"
	    " zfs bookmark " POOL "/a@z-first " POOL "/a#mark &&"
	    " head -c 1M /dev/urandom >" MOUNTED_AT "/a/file && zpool sync " POOL " &&"
	    " zfs snapshot " POOL "/a@second && rm " MOUNTED_AT "/a/file && zpool sync " POOL));
	test_props(zfs, POOL "/a");
	test_props(zfs, POOL "/a/b");
	test_props(zfs, POOL "/v");
	test_listings(zfs);
	test_mount_point(zfs);
	test_snapshots(zfs);
	test_user_space(zfs);
	free(output("zfs release keep " POOL "/a@z-first && zfs destroy -r " POOL "/a && zfs destroy " POOL "/v"));
}
