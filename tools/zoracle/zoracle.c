// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <zlib.h>

static int
get(uint32_t *v)
{
	unsigned char b[4];
	size_t n = fread(b, 1, 4, stdin);
	if (n == 0 && feof(stdin))
		return (0);
	if (n != 4)
		exit(2);
	*v = b[0] | (uint32_t)b[1] << 8 | (uint32_t)b[2] << 16 |
	    (uint32_t)b[3] << 24;
	return (1);
}

static void
put(uint32_t v)
{
	unsigned char b[4] = { v, v >> 8, v >> 16, v >> 24 };
	if (fwrite(b, 1, 4, stdout) != 4)
		exit(2);
}

static unsigned char *
bytes(uint32_t len)
{
	unsigned char *buf = malloc(len + 1);
	if (buf == NULL || fread(buf, 1, len, stdin) != len)
		exit(2);
	return (buf);
}

static void
answer(int status, const unsigned char *buf, uint32_t len)
{
	put((uint32_t)status);
	put(len);
	if (fwrite(buf, 1, len, stdout) != len)
		exit(2);
}

static void
deflate_one(void)
{
	uint32_t level, strategy, len;
	if (!get(&level))
		exit(0);
	if (!get(&strategy) || !get(&len))
		exit(2);
	unsigned char *in = bytes(len);
	z_stream z = { 0 };
	if (deflateInit2(&z, (int)level, Z_DEFLATED, 15, 8, (int)strategy) !=
	    Z_OK)
		exit(2);
	uLong bound = deflateBound(&z, len);
	unsigned char *out = malloc(bound);
	if (out == NULL)
		exit(2);
	z.next_in = in;
	z.avail_in = len;
	z.next_out = out;
	z.avail_out = bound;
	if (deflate(&z, Z_FINISH) != Z_STREAM_END)
		exit(2);
	answer(Z_OK, out, (uint32_t)z.total_out);
	deflateEnd(&z);
	free(in);
	free(out);
}

static void
inflate_one(void)
{
	uint32_t limit, len;
	if (!get(&limit))
		exit(0);
	if (!get(&len))
		exit(2);
	unsigned char *in = bytes(len);
	unsigned char *out = malloc(limit + 1);
	if (out == NULL)
		exit(2);
	uLongf out_len = limit;
	int status = uncompress(out, &out_len, in, len);
	answer(status, out, status == Z_OK ? (uint32_t)out_len : 0);
	free(in);
	free(out);
}

int
main(int argc, char **argv)
{
	if (argc != 2 || (strcmp(argv[1], "deflate") != 0 &&
	    strcmp(argv[1], "inflate") != 0)) {
		fprintf(stderr, "usage: zoracle deflate|inflate\n");
		return (2);
	}
	int inflating = strcmp(argv[1], "inflate") == 0;
	for (;;) {
		if (inflating)
			inflate_one();
		else
			deflate_one();
		fflush(stdout);
	}
}
