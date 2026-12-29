// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/fs/zfs.h>
#include <zfeature_common.h>
#include <zfs_namecheck.h>
#include "zfs_prop.h"

static const char *const why_names[] = {
	[NAME_ERR_LEADING_SLASH] = "LEADING_SLASH",
	[NAME_ERR_EMPTY_COMPONENT] = "EMPTY_COMPONENT",
	[NAME_ERR_TRAILING_SLASH] = "TRAILING_SLASH",
	[NAME_ERR_INVALCHAR] = "INVALCHAR",
	[NAME_ERR_MULTIPLE_DELIMITERS] = "MULTIPLE_DELIMITERS",
	[NAME_ERR_NOLETTER] = "NOLETTER",
	[NAME_ERR_RESERVED] = "RESERVED",
	[NAME_ERR_DISKLIKE] = "DISKLIKE",
	[NAME_ERR_TOOLONG] = "TOOLONG",
	[NAME_ERR_SELF_REF] = "SELF_REF",
	[NAME_ERR_PARENT_REF] = "PARENT_REF",
	[NAME_ERR_NO_AT] = "NO_AT",
	[NAME_ERR_NO_POUND] = "NO_POUND",
};

/*
 * For each name on stdin, one per line: entity_namecheck's verdict, the byte
 * it found invalid, and whether dataset_nestcheck takes the name.
 */
static int
names(void)
{
	char *line = NULL;
	size_t cap = 0;
	ssize_t len;

	while ((len = getline(&line, &cap, stdin)) > 0) {
		if (line[len - 1] == '\n')
			line[len - 1] = '\0';
		namecheck_err_t why = 0;
		char what = 0;
		int bad = entity_namecheck(line, &why, &what);
		printf("%s\t%u\t%s\n", bad == 0 ? "OK" : why_names[why],
		    bad != 0 && why == NAME_ERR_INVALCHAR ?
		    (unsigned char)what : 0,
		    dataset_nestcheck(line) == 0 ? "shallow" : "deep");
	}
	free(line);
	return (0);
}

static void
dump(const char *class, const zprop_desc_t *table, int count)
{
	for (int i = 0; i < count; i++) {
		const zprop_desc_t *pd = &table[i];
		if (pd->pd_name == NULL)
			continue;
		printf("%s\t%d\t%s\t%d\t%llu\t%s\t%d\t%d\t%d\t%s", class,
		    pd->pd_propnum, pd->pd_name, (int)pd->pd_proptype,
		    (unsigned long long)pd->pd_numdefault,
		    pd->pd_strdefault == NULL ? "(null)" : pd->pd_strdefault,
		    (int)pd->pd_attr, pd->pd_types, (int)pd->pd_visible,
		    pd->pd_values == NULL ? "(null)" : pd->pd_values);
		for (size_t j = 0; j < pd->pd_table_size; j++)
			printf("\t%s=%llu", pd->pd_table[j].pi_name,
			    (unsigned long long)pd->pd_table[j].pi_value);
		printf("\n");
	}
}

int
main(int argc, char **argv)
{
	if (argc > 1 && strcmp(argv[1], "names") == 0)
		return (names());
	zfs_prop_init();
	zpool_prop_init();
	vdev_prop_init();
	zpool_feature_init();
	dump("dataset", zfs_prop_get_table(), ZFS_NUM_PROPS);
	dump("pool", zpool_prop_get_table(), ZPOOL_NUM_PROPS);
	dump("vdev", vdev_prop_get_table(), VDEV_NUM_PROPS);
	for (int i = 0; i < SPA_FEATURES; i++) {
		const zfeature_info_t *fi = &spa_feature_table[i];
		printf("feature\t%d\t%s\t%s\t%d\t", i, fi->fi_guid,
		    fi->fi_uname, (int)fi->fi_flags);
		for (int j = 0; fi->fi_depends[j] != SPA_FEATURE_NONE; j++)
			printf("%s%s", j == 0 ? "" : ",",
			    spa_feature_table[fi->fi_depends[j]].fi_uname);
		printf("\n");
	}
	return (0);
}
