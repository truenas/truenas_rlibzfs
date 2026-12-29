/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
/*
 * Usage: ctest [live]
 *
 * Calls libtruenas_rlibzfs as a C program does. With "live" it also runs the calls that
 * need the ZFS module and root, on pools of its own, and compares what they
 * return with zfs and zpool.
 */
#include <signal.h>
#include <stdarg.h>
#include <sys/wait.h>
#include <unistd.h>

#include "ctest.h"

static void
end(const char *what, const char *file, int line)
{
	fprintf(stderr, "%s:%d: %s\n", file, line, what);
	exit(1);
}

void
check(bool holds, const char *what, const char *file, int line)
{
	if (!holds)
		end(what, file, line);
}

void
works(bool holds, const char *what, const char *file, int line)
{
	if (holds)
		return;
	fprintf(stderr, "%s\n", rlibzfs_last_error()->text);
	end(what, file, line);
}

void
same(const char *left, const char *right, const char *what, const char *file, int line)
{
	if (left == right || (left != NULL && right != NULL && strcmp(left, right) == 0))
		return;
	fprintf(stderr, "\"%s\" is not \"%s\"\n", left ? left : "NULL", right ? right : "NULL");
	end(what, file, line);
}

void
failed(enum rlibzfs_code code, int errnum, const char *what, const char *file, int line)
{
	int given = errno;
	const struct rlibzfs_error *error = rlibzfs_last_error();

	if (error->code == code && (int)error->area == (int)code / 100 && error->errnum == errnum && given == errnum)
		return;
	fprintf(stderr, "area %d, code %d, errnum %d and errno %d: %s\n", (int)error->area, (int)error->code,
	    error->errnum, given, error->text);
	end(what, file, line);
}

char *
output(const char *format, ...)
{
	char command[4096], *text = NULL;
	size_t size = 0, length = 0, got;
	va_list args;
	FILE *pipe;

	va_start(args, format);
	vsnprintf(command, sizeof(command), format, args);
	va_end(args);
	pipe = popen(command, "r");
	CHECK(pipe != NULL);
	do {
		size += 65536;
		text = realloc(text, size);
		CHECK(text != NULL);
		got = fread(text + length, 1, size - length - 1, pipe);
		length += got;
	} while (got > 0);
	if (pclose(pipe) != 0)
		end(command, __FILE__, __LINE__);
	while (length > 0 && text[length - 1] == '\n')
		length--;
	text[length] = '\0';
	return text;
}

/* Something that is not the program's to free ends it rather than corrupting the heap. */
static void
test_free(void)
{
	int status = 0;
	pid_t child;

	rlibzfs_free(NULL);
	fflush(NULL);
	child = fork();
	CHECK(child != -1);
	if (child == 0) {
		union {
			max_align_t align;
			char bytes[256];
		} other;

		memset(&other, 0xff, sizeof(other));
		if (freopen("/dev/null", "w", stderr) == NULL)
			_exit(1);
		rlibzfs_free(other.bytes + 128);
		_exit(0);
	}
	CHECK(waitpid(child, &status, 0) == child);
	CHECK(WIFSIGNALED(status) && WTERMSIG(status) == SIGABRT);
}

static void
remove_pool(void)
{
	free(output("for pool in " POOL " " POOL "-new " POOL "-new2; do zpool destroy -f $pool 2>/dev/null; done; rm -rf "
	    FILES));
}

static void
test_live(void)
{
	struct rlibzfs *zfs = rlibzfs_open(NULL);

	WORKS(zfs != NULL);
	remove_pool();
	free(output("mkdir " FILES " && cd " FILES " && truncate -s 256M disk0 disk1 disk2 disk3 disk4 disk5 disk6"
	    " disk7 && zpool create -f -O mountpoint=" MOUNTED_AT " " POOL " mirror $PWD/disk0 $PWD/disk1 log $PWD/disk2"
	    " special mirror $PWD/disk3 $PWD/disk4 dedup $PWD/disk5 spare $PWD/disk6 cache $PWD/disk7"));
	test_handle(zfs);
	test_reading(zfs);
	test_pools(zfs);
	test_events(zfs);
	test_changing(zfs);
	test_keys(zfs);
	test_importing(zfs);
	test_maintaining(zfs);
	test_replicating(zfs);
	remove_pool();
	rlibzfs_close(zfs);
}

int
main(int argc, char **argv)
{
	bool live = argc == 2 && strcmp(argv[1], "live") == 0;

	if (argc > 1 && !live) {
		fprintf(stderr, "usage: ctest [live]\n");
		return (2);
	}
	test_free();
	test_tables();
	if (live)
		test_live();
	printf("ctest%s passed\n", live ? " live" : "");
	return (0);
}
