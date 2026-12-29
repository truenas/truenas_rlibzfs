/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#ifndef CTEST_H
#define CTEST_H

#include <errno.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <truenas_rlibzfs.h>

/* Ends the program unless the condition holds. */
#define CHECK(condition) check((condition), #condition, __FILE__, __LINE__)
/* Ends the program with the library's last error unless the condition holds. */
#define WORKS(condition) works((condition), #condition, __FILE__, __LINE__)
/* Ends the program unless both are the same text. */
#define SAME(left, right) same((left), (right), #left " is " #right, __FILE__, __LINE__)
/* Ends the program unless the call before it failed for the reason and with the errno. */
#define FAILED(code, errnum) failed((code), (errnum), #code, __FILE__, __LINE__)

void check(bool holds, const char *what, const char *file, int line);
void works(bool holds, const char *what, const char *file, int line);
void same(const char *left, const char *right, const char *what, const char *file, int line);
void failed(enum rlibzfs_code code, int errnum, const char *what, const char *file, int line);

/* What a shell command prints, without its last newline. The program frees it. */
char *output(const char *format, ...) __attribute__((format(printf, 1, 2)));

/* Whether the text has the line. */
bool has_line(const char *text, const char *line);
/*
 * Ends the program unless the properties are those that zfs get or zpool get printed with -Hpo property,value,source.
 * It returns how many pool features were printed among them.
 */
size_t compare_props(const struct rlibzfs_props *props, const char *printed);

/*
 * The live tests' pool, which is mounted there and has nothing in it at first. Its vdevs are the files disk0 to disk7:
 * a mirror of two, a log device, a special mirror of two, a dedup device, a hot spare and a cache device.
 */
#define POOL "ctest"
#define FILES "/var/tmp/ctest-pool"
#define MOUNTED_AT FILES "/mnt"

/* The areas of the library. Those that take a handle need the module and root. */
void test_tables(void);
void test_handle(struct rlibzfs *zfs);
void test_reading(struct rlibzfs *zfs);
void test_pools(struct rlibzfs *zfs);
void test_events(struct rlibzfs *zfs);
void test_changing(struct rlibzfs *zfs);
void test_keys(struct rlibzfs *zfs);
void test_importing(struct rlibzfs *zfs);
void test_maintaining(struct rlibzfs *zfs);
void test_replicating(struct rlibzfs *zfs);

#endif
