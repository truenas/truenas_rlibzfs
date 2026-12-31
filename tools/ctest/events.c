/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include <signal.h>
#include <sys/stat.h>
#include <sys/time.h>

#include "ctest.h"

static void
interrupt(int number)
{
	(void)number;
}

static void
test_queue(struct rlibzfs *zfs)
{
	struct sigaction action = { .sa_handler = interrupt };
	struct itimerval soon = { .it_value = { .tv_usec = 100000 } };
	struct rlibzfs_events *list = rlibzfs_events(zfs);
	const struct rlibzfs_event *event;
	uint64_t before = 0, last = 0;

	WORKS(list != NULL);
	while ((event = rlibzfs_events_read(list)) != NULL) {
		CHECK(event->eid > last && event->time_sec > 1700000000 && event->list.size > 0);
		before = last;
		last = event->eid;
	}
	WORKS(errno == 0);
	CHECK(before > 0);

	WORKS(rlibzfs_events_seek(list, before) == 0);
	event = rlibzfs_events_read(list);
	WORKS(event != NULL);
	CHECK(event->eid == last);
	WORKS(rlibzfs_events_seek(list, RLIBZFS_EVENTS_START) == 0);
	event = rlibzfs_events_read(list);
	WORKS(event != NULL);
	CHECK(event->eid < last);
	CHECK(rlibzfs_events_seek(list, last + 1000) == -1);
	FAILED(RLIBZFS_E_KERNEL_FAILED, ENOENT);

	/* A signal ends the wait for an event, and the listing goes on. */
	WORKS(rlibzfs_events_seek(list, RLIBZFS_EVENTS_END) == 0);
	CHECK(rlibzfs_events_read(list) == NULL && errno == 0);
	WORKS(rlibzfs_events_set_blocking(list, true) == 0);
	CHECK(sigaction(SIGALRM, &action, NULL) == 0 && setitimer(ITIMER_REAL, &soon, NULL) == 0);
	CHECK(rlibzfs_events_read(list) == NULL);
	FAILED(RLIBZFS_E_KERNEL_FAILED, EINTR);
	free(output("zfs create " POOL "/event"));
	do {
		event = rlibzfs_events_read(list);
		WORKS(event != NULL);
	} while (event->history == NULL || strcmp(event->history->internal_name, "create") != 0);
	SAME(event->event_class, "sysevent.fs.zfs.history_event");
	SAME(event->pool, POOL);
	SAME(event->history->resource, POOL "/event");
	rlibzfs_events_close(list);
	free(output("zfs destroy " POOL "/event"));
}

static void
test_history(struct rlibzfs *zfs)
{
	struct rlibzfs_pool_history_args args = { .pool = POOL };
	struct rlibzfs_history *list = rlibzfs_pool_history(zfs, &args);
	const struct rlibzfs_history_record *record;
	char *printed = output("zpool history " POOL " | sed -n 's/^[0-9.:-]\\{19\\} //p'");
	size_t commands = 0, internal = 0;
	uint64_t offset = 0;

	WORKS(list != NULL);
	while ((record = rlibzfs_history_read(list)) != NULL) {
		CHECK(record->time != RLIBZFS_NONE && has_line(printed, record->command));
		CHECK(record->who == 0 && record->ioctl == NULL && record->input.bytes == NULL);
		commands++;
	}
	WORKS(errno == 0);
	CHECK(commands > 0);
	for (const char *at = printed; at != NULL; at = strchr(at + 1, '\n'))
		commands--;
	CHECK(commands == 0);
	WORKS(rlibzfs_history_offset(list, &offset) == 0);
	CHECK(offset > 0);
	rlibzfs_history_close(list);
	free(printed);

	args.include_internal = true;
	list = rlibzfs_pool_history(zfs, &args);
	WORKS(list != NULL);
	while ((record = rlibzfs_history_read(list)) != NULL)
		internal += record->command == NULL && record->internal_name != NULL;
	WORKS(errno == 0);
	CHECK(internal > 0);
	rlibzfs_history_close(list);

	args.offset = offset;
	list = rlibzfs_pool_history(zfs, &args);
	WORKS(list != NULL);
	CHECK(rlibzfs_history_read(list) == NULL && errno == 0);
	rlibzfs_history_close(list);
}

static void
test_error_log(struct rlibzfs *zfs)
{
	struct rlibzfs_error_entries *log = rlibzfs_error_log(zfs, POOL);
	struct rlibzfs_error_entry entry = { 0 };
	struct stat file;
	char *text;

	WORKS(log != NULL);
	CHECK(log->count == 0);
	rlibzfs_free(log);

	free(output("zfs create " POOL "/a && mkdir " MOUNTED_AT "/a/dir && touch " MOUNTED_AT "/a/dir/file"
	    " && zpool sync " POOL));
	CHECK(stat(MOUNTED_AT "/a/dir/file", &file) == 0);
	text = output("zfs get -Hpo value objsetid " POOL "/a");
	entry.objset = strtoull(text, NULL, 10);
	entry.object = file.st_ino;
	free(text);
	text = rlibzfs_error_entry_path(zfs, POOL, &entry);
	WORKS(text != NULL);
	SAME(text, MOUNTED_AT "/a/dir/file");
	rlibzfs_free(text);
	text = rlibzfs_resource_name_by_id(zfs, POOL, entry.objset);
	WORKS(text != NULL);
	SAME(text, POOL "/a");
	rlibzfs_free(text);
	text = rlibzfs_object_path(zfs, POOL "/a", entry.object);
	WORKS(text != NULL);
	SAME(text, "/dir/file");
	rlibzfs_free(text);
	CHECK(rlibzfs_error_log(zfs, POOL "x") == NULL);
	FAILED(RLIBZFS_E_KERNEL_FAILED, ENOENT);
	free(output("zfs destroy " POOL "/a"));
}

void
test_events(struct rlibzfs *zfs)
{
	test_queue(zfs);
	test_history(zfs);
	test_error_log(zfs);
}
