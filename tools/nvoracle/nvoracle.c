// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/nvpair.h>

static void
must(int err, const char *what)
{
	if (err != 0) {
		fprintf(stderr, "%s: %s\n", what, strerror(err));
		exit(2);
	}
}

static nvlist_t *
alloc(int flags)
{
	nvlist_t *l;
	must(nvlist_alloc(&l, flags, 0), "nvlist_alloc");
	return (l);
}

static nvlist_t *
fx_empty(void)
{
	return (alloc(NV_UNIQUE_NAME));
}

static nvlist_t *
fx_empty_noflags(void)
{
	return (alloc(0));
}

static nvlist_t *
fx_scalars(void)
{
	nvlist_t *l = alloc(NV_UNIQUE_NAME);
	must(nvlist_add_boolean(l, "b"), "b");
	must(nvlist_add_boolean_value(l, "bv", B_TRUE), "bv");
	must(nvlist_add_byte(l, "y", 0xab), "y");
	must(nvlist_add_int8(l, "i8", -5), "i8");
	must(nvlist_add_uint8(l, "u8", 250), "u8");
	must(nvlist_add_int16(l, "i16", -1234), "i16");
	must(nvlist_add_uint16(l, "u16", 54321), "u16");
	must(nvlist_add_int32(l, "i32", -123456), "i32");
	must(nvlist_add_uint32(l, "u32", 4000000000u), "u32");
	must(nvlist_add_int64(l, "i64", -9000000000000000000ll), "i64");
	must(nvlist_add_uint64(l, "u64", 18446744073709551614ull), "u64");
	must(nvlist_add_hrtime(l, "hr", 123456789), "hr");
	must(nvlist_add_double(l, "dbl", 3.5), "dbl");
	must(nvlist_add_string(l, "s", "hello"), "s");
	must(nvlist_add_string(l, "es", ""), "es");
	return (l);
}

static nvlist_t *
fx_arrays(void)
{
	nvlist_t *l = alloc(NV_UNIQUE_NAME);
	boolean_t ba[] = { B_TRUE, B_FALSE, B_TRUE };
	uchar_t ya[] = { 1, 2, 3 };
	int8_t i8a[] = { -1, 0, 1 };
	uint8_t u8a[] = { 0, 128, 255 };
	int16_t i16a[] = { -300, 300 };
	uint16_t u16a[] = { 1, 65535 };
	int32_t i32a[] = { -70000, 70000 };
	uint32_t u32a[] = { 1, 4294967295u };
	int64_t i64a[] = { -1, 1 };
	uint64_t u64a[] = { 0, 1, 2, 3, 4 };
	const char *sa[] = { "a", "bc", "", "defgh" };
	must(nvlist_add_boolean_array(l, "ba", ba, 3), "ba");
	must(nvlist_add_byte_array(l, "ya", ya, 3), "ya");
	must(nvlist_add_int8_array(l, "i8a", i8a, 3), "i8a");
	must(nvlist_add_uint8_array(l, "u8a", u8a, 3), "u8a");
	must(nvlist_add_int16_array(l, "i16a", i16a, 2), "i16a");
	must(nvlist_add_uint16_array(l, "u16a", u16a, 2), "u16a");
	must(nvlist_add_int32_array(l, "i32a", i32a, 2), "i32a");
	must(nvlist_add_uint32_array(l, "u32a", u32a, 2), "u32a");
	must(nvlist_add_int64_array(l, "i64a", i64a, 2), "i64a");
	must(nvlist_add_uint64_array(l, "u64a", u64a, 5), "u64a");
	must(nvlist_add_string_array(l, "sa", sa, 4), "sa");
	must(nvlist_add_uint64_array(l, "u64e", NULL, 0), "u64e");
	must(nvlist_add_string_array(l, "sae", NULL, 0), "sae");
	must(nvlist_add_nvlist_array(l, "nae", NULL, 0), "nae");
	return (l);
}

static nvlist_t *
fx_nested(void)
{
	nvlist_t *l = alloc(NV_UNIQUE_NAME);
	nvlist_t *child = alloc(NV_UNIQUE_NAME);
	nvlist_t *grand = alloc(NV_UNIQUE_NAME);
	must(nvlist_add_string(grand, "y", "z"), "y");
	must(nvlist_add_uint64(child, "x", 1), "x");
	must(nvlist_add_nvlist(child, "grand", grand), "grand");
	must(nvlist_add_nvlist(l, "child", child), "child");
	must(nvlist_add_uint64(l, "after", 2), "after");
	nvlist_free(grand);
	nvlist_free(child);
	return (l);
}

static nvlist_t *
fx_nvarray(void)
{
	nvlist_t *l = alloc(NV_UNIQUE_NAME);
	nvlist_t *a = alloc(NV_UNIQUE_NAME);
	nvlist_t *b = alloc(NV_UNIQUE_NAME);
	nvlist_t *c = alloc(NV_UNIQUE_NAME_TYPE);
	uint64_t two[] = { 1, 2 };
	must(nvlist_add_uint64(a, "a", 1), "a");
	must(nvlist_add_string(b, "b", "two"), "b");
	must(nvlist_add_uint64_array(b, "c", two, 2), "c");
	nvlist_t *arr[] = { a, b, c };
	must(nvlist_add_nvlist_array(l, "children", (const nvlist_t * const *)arr, 3), "children");
	must(nvlist_add_boolean(l, "tail"), "tail");
	nvlist_free(a);
	nvlist_free(b);
	nvlist_free(c);
	return (l);
}

static nvlist_t *
fx_dupes(void)
{
	nvlist_t *l = alloc(0);
	must(nvlist_add_uint64(l, "k", 1), "k1");
	must(nvlist_add_uint64(l, "k", 2), "k2");
	must(nvlist_add_string(l, "k", "s"), "k3");
	return (l);
}

static nvlist_t *
fx_unique_type(void)
{
	nvlist_t *l = alloc(NV_UNIQUE_NAME_TYPE);
	must(nvlist_add_uint64(l, "k", 1), "k1");
	must(nvlist_add_string(l, "k", "s"), "k2");
	must(nvlist_add_uint64(l, "k", 3), "k3");
	return (l);
}

static nvlist_t *
fx_replace(void)
{
	nvlist_t *l = alloc(NV_UNIQUE_NAME);
	must(nvlist_add_uint64(l, "a", 1), "a1");
	must(nvlist_add_uint64(l, "b", 2), "b");
	must(nvlist_add_uint64(l, "a", 3), "a2");
	return (l);
}

static nvlist_t *
fx_names(void)
{
	nvlist_t *l = alloc(NV_UNIQUE_NAME);
	char name[101];
	for (int len = 1; len <= 10; len++) {
		memset(name, 'a' + len - 1, len);
		name[len] = '\0';
		must(nvlist_add_uint8(l, name, len), "name");
	}
	memset(name, 'z', 100);
	name[100] = '\0';
	must(nvlist_add_uint8(l, name, 100), "long");
	return (l);
}

static nvlist_t *
fx_deep20(void)
{
	nvlist_t *inner = alloc(NV_UNIQUE_NAME);
	must(nvlist_add_uint64(inner, "leaf", 20), "leaf");
	for (int depth = 19; depth >= 0; depth--) {
		nvlist_t *outer = alloc(NV_UNIQUE_NAME);
		must(nvlist_add_nvlist(outer, "c", inner), "c");
		nvlist_free(inner);
		inner = outer;
	}
	return (inner);
}

static nvlist_t *
fx_pool_like(void)
{
	nvlist_t *l = alloc(NV_UNIQUE_NAME);
	nvlist_t *root = alloc(NV_UNIQUE_NAME);
	nvlist_t *disk = alloc(NV_UNIQUE_NAME);
	nvlist_t *feat = alloc(NV_UNIQUE_NAME);
	uint64_t rs[] = { 7, 0, 1024, 4096, 4096 };
	uint64_t ds[] = { 7, 0, 512, 2048, 2048 };
	must(nvlist_add_string(disk, "type", "disk"), "type");
	must(nvlist_add_uint64(disk, "id", 0), "id");
	must(nvlist_add_uint64(disk, "guid", 0x1122334455667788ull), "guid");
	must(nvlist_add_string(disk, "path", "/dev/sda1"), "path");
	must(nvlist_add_uint64_array(disk, "vdev_stats", ds, 5), "vs");
	must(nvlist_add_string(root, "type", "root"), "rtype");
	must(nvlist_add_uint64(root, "id", 0), "rid");
	must(nvlist_add_uint64(root, "guid", 42), "rguid");
	nvlist_t *kids[] = { disk };
	must(nvlist_add_nvlist_array(root, "children", (const nvlist_t * const *)kids, 1), "children");
	must(nvlist_add_uint64_array(root, "vdev_stats", rs, 5), "rvs");
	must(nvlist_add_uint64(l, "version", 5000), "version");
	must(nvlist_add_string(l, "name", "tank"), "name");
	must(nvlist_add_uint64(l, "state", 0), "state");
	must(nvlist_add_uint64(l, "pool_guid", 0x0102030405060708ull), "pool_guid");
	must(nvlist_add_nvlist(l, "vdev_tree", root), "vdev_tree");
	must(nvlist_add_nvlist(l, "features_for_read", feat), "ffr");
	nvlist_free(disk);
	nvlist_free(root);
	nvlist_free(feat);
	return (l);
}

static const struct {
	const char *name;
	nvlist_t *(*build)(void);
} fixtures[] = {
	{ "empty", fx_empty },
	{ "empty_noflags", fx_empty_noflags },
	{ "scalars", fx_scalars },
	{ "arrays", fx_arrays },
	{ "nested", fx_nested },
	{ "nvarray", fx_nvarray },
	{ "dupes", fx_dupes },
	{ "unique_type", fx_unique_type },
	{ "replace", fx_replace },
	{ "names", fx_names },
	{ "deep20", fx_deep20 },
	{ "pool_like", fx_pool_like },
};

static void
write_packed(nvlist_t *l)
{
	char *buf = NULL;
	size_t len = 0;
	must(nvlist_pack(l, &buf, &len, NV_ENCODE_NATIVE, 0), "nvlist_pack");
	if (fwrite(buf, 1, len, stdout) != len)
		exit(2);
	free(buf);
}

static char *
read_all(FILE *f, size_t *lenp)
{
	size_t cap = 1 << 16, len = 0, n;
	char *buf = malloc(cap);
	while ((n = fread(buf + len, 1, cap - len, f)) > 0) {
		len += n;
		if (len == cap)
			buf = realloc(buf, cap *= 2);
	}
	*lenp = len;
	return (buf);
}

static void
put32(uint32_t v)
{
	if (fwrite(&v, sizeof (v), 1, stdout) != 1)
		exit(2);
}

static int
batch(int encoding)
{
	size_t len, at = 0;
	char *in = read_all(stdin, &len);
	while (at < len) {
		uint32_t n;
		if (len - at < sizeof (n))
			return (2);
		memcpy(&n, in + at, sizeof (n));
		at += sizeof (n);
		if (len - at < n)
			return (2);
		char *rec = malloc(n ? n : 1);
		memcpy(rec, in + at, n);
		at += n;

		nvlist_t *l;
		char *out = NULL;
		size_t outlen = 0;
		int err = nvlist_unpack(rec, n, &l, 0);
		if (err == 0) {
			err = nvlist_pack(l, &out, &outlen, encoding, 0);
			if (err != 0)
				err += 1000;
			nvlist_free(l);
		}
		put32(err);
		put32(err == 0 ? outlen : 0);
		if (err == 0 && fwrite(out, 1, outlen, stdout) != outlen)
			exit(2);
		free(out);
		free(rec);
	}
	free(in);
	return (0);
}

int
main(int argc, char **argv)
{
	size_t count = sizeof (fixtures) / sizeof (fixtures[0]);
	if (argc == 2 && strcmp(argv[1], "list") == 0) {
		for (size_t i = 0; i < count; i++)
			printf("%s\n", fixtures[i].name);
		return (0);
	}
	if (argc == 2 && strcmp(argv[1], "batch") == 0)
		return (batch(NV_ENCODE_NATIVE));
	if (argc == 3 && strcmp(argv[1], "batch") == 0 &&
	    strcmp(argv[2], "xdr") == 0)
		return (batch(NV_ENCODE_XDR));
	if (argc == 3 && strcmp(argv[1], "fixture") == 0) {
		for (size_t i = 0; i < count; i++) {
			if (strcmp(argv[2], fixtures[i].name) == 0) {
				nvlist_t *l = fixtures[i].build();
				write_packed(l);
				nvlist_free(l);
				return (0);
			}
		}
		fprintf(stderr, "no fixture %s\n", argv[2]);
		return (1);
	}
	fprintf(stderr, "usage: nvoracle list | fixture NAME | batch [xdr]\n");
	return (1);
}
