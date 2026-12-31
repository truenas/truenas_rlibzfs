/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include <fcntl.h>
#include <unistd.h>

#include "ctest.h"

#define FROM POOL "/from"
#define TO POOL "/to"
#define STREAM FILES "/stream"

static int
opened(const char *path, int flags)
{
	int file = open(path, flags, 0600);

	CHECK(file != -1);
	return (file);
}

static void
prints(const char *command, const char *expected)
{
	char *printed = output("%s", command);

	SAME(printed, expected);
	free(printed);
}

/* Ends the program unless only that snapshot was received, and frees the summary. */
static void
received(struct rlibzfs_receive_summary *summary, const char *snapshot)
{
	CHECK(summary != NULL && summary->num_received == 1 && summary->num_not_mounted == 0);
	SAME(summary->received[0], snapshot);
	CHECK(summary->bytes_read > 0);
	rlibzfs_free(summary);
}

static void
test_send(struct rlibzfs *zfs)
{
	const struct rlibzfs_new_prop atime = { .name = "atime", .text = "off" };
	struct rlibzfs_send_args send = {
		.stream = { .snapshot = FROM "@2", .from_name = "@1", .compressed = true },
		.output = opened(STREAM, O_WRONLY | O_CREAT | O_TRUNC),
	};
	struct rlibzfs_receive_args receive = { .target = TO, .props = &atime, .num_props = 1, .no_mount = true };
	struct rlibzfs_receive_summary *summary;
	uint64_t size = 0;
	char printed[32];

	WORKS(rlibzfs_send(zfs, &send) == 0);
	close(send.output);
	free(output("zfs send -c -i @1 " FROM "@2 | cmp - " STREAM));
	WORKS(rlibzfs_estimate_send_size(zfs, &send.stream, &size) == 0);
	snprintf(printed, sizeof(printed), "%" PRIu64, size);
	prints("zfs send -nP -c -i @1 " FROM "@2 | awk '$1 == \"size\" {print $2}'", printed);

	receive.input = opened(STREAM, O_RDONLY);
	CHECK(rlibzfs_receive(zfs, &receive, &summary) == -1 && summary == NULL);
	close(receive.input);
	free(output("zfs send " FROM "@1 >" STREAM));
	receive.input = opened(STREAM, O_RDONLY);
	WORKS(rlibzfs_receive(zfs, &receive, &summary) == 0);
	close(receive.input);
	received(summary, TO "@1");
	prints("zfs get -Ho value atime,mounted " TO " | tr '\\n' ' '", "off no ");
}

/* A receive of half a stream leaves a token, which sends the rest or is given up. */
static void
test_resume(struct rlibzfs *zfs)
{
	struct rlibzfs_receive_args receive = { .target = TO, .resumable = true };
	struct rlibzfs_resume_send_args resume = { .output = -1 };
	struct rlibzfs_resume_token *token;
	char *text;

	free(output("zfs send -i @1 " FROM "@2 | head -c 700000 >" STREAM));
	receive.input = opened(STREAM, O_RDONLY);
	CHECK(rlibzfs_receive(zfs, &receive, NULL) == -1);
	CHECK(rlibzfs_last_error()->code == RLIBZFS_E_REPLICATION_TRUNCATED);
	close(receive.input);
	text = output("zfs get -Ho value receive_resume_token " TO);
	token = rlibzfs_decode_resume_token(text);
	WORKS(token != NULL);
	SAME(token->to_name, FROM "@2");
	CHECK(token->bytes > 0 && token->from_guid != RLIBZFS_NONE && !token->raw && token->redact_snaps == NULL);
	rlibzfs_free(token);

	resume.stream.token = text;
	resume.output = opened(STREAM, O_WRONLY | O_TRUNC);
	WORKS(rlibzfs_resume_send(zfs, &resume) == 0);
	close(resume.output);
	free(output("zfs send -t %s | cmp - " STREAM, text));
	free(text);
	free(output("head -c 100000 " STREAM " >" STREAM ".half"));
	receive.input = opened(STREAM ".half", O_RDONLY);
	CHECK(rlibzfs_receive(zfs, &receive, NULL) == -1);
	close(receive.input);
	WORKS(rlibzfs_abort_resumable_receive(zfs, TO) == 0);
	prints("zfs get -Ho value receive_resume_token " TO, "-");
	CHECK(rlibzfs_abort_resumable_receive(zfs, TO) == -1);
	FAILED(RLIBZFS_E_REPLICATION_NO_RESUMABLE_STATE, ENOENT);
	CHECK(rlibzfs_decode_resume_token("1-2-3") == NULL);
	FAILED(RLIBZFS_E_REPLICATION_BAD_RESUME_TOKEN, EINVAL);
}

static void
test_local(struct rlibzfs *zfs)
{
	const struct rlibzfs_send_stream stream = { .snapshot = FROM "@2", .from_name = "@1" };
	struct rlibzfs_send_progress *progress = rlibzfs_new_send_progress();
	struct rlibzfs_replication_cancel *cancel = rlibzfs_new_replication_cancel();
	const struct rlibzfs_local_replicate_args args = {
		.stream = &stream, .target = TO, .progress = progress, .cancel = cancel,
	};
	struct rlibzfs_receive_summary *summary;

	WORKS(progress != NULL && cancel != NULL);
	WORKS(rlibzfs_local_replicate(zfs, &args, &summary) == 0);
	received(summary, TO "@2");
	CHECK(rlibzfs_send_status(zfs, progress) == NULL && errno == 0);
	WORKS(rlibzfs_cancel_replication(cancel) == 0);
	CHECK(rlibzfs_local_replicate(zfs, &args, NULL) == -1);
	CHECK(rlibzfs_last_error()->code == RLIBZFS_E_REPLICATION_CANCELLED);
	rlibzfs_free(progress);
	rlibzfs_free(cancel);
}

void
test_replicating(struct rlibzfs *zfs)
{
	free(output("zfs create " FROM " && zfs snapshot " FROM "@1 && (yes | head -c 1M; head -c 1M /dev/urandom) >"
	    MOUNTED_AT "/from/file && zfs snapshot " FROM "@2"));
	test_send(zfs);
	test_resume(zfs);
	test_local(zfs);
	free(output("zfs mount " TO " && cmp " MOUNTED_AT "/from/file " MOUNTED_AT "/to/file && zfs destroy -r " FROM
	    " && zfs destroy -r " TO " && rm " STREAM " " STREAM ".half"));
}
