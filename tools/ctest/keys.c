/* SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS */
/* SPDX-License-Identifier: MIT */
#include "ctest.h"

#define ENC POOL "/enc"
#define KEY_FILE FILES "/key"
#define KEY_URI "file://" KEY_FILE

static const char raw[] = "0123456789abcdefghijklmnopqrstuv";
static const char hex[] = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

/* Ends the program unless zfs get prints that value. */
static void
value_is(const char *resource, const char *property, const char *expected)
{
	char *printed = output("zfs get -Hpo value %s %s", property, resource);

	SAME(printed, expected);
	free(printed);
}

static bool
is_key(struct rlibzfs *zfs, const struct rlibzfs_load_encryption_key_args *args)
{
	bool is_key = false;

	WORKS(rlibzfs_check_encryption_key(zfs, args, &is_key) == 0);
	return (is_key);
}

static void
test_load(struct rlibzfs *zfs)
{
	struct rlibzfs_load_encryption_key_args args = { .resource = ENC, .key = raw, .key_size = 32 };

	CHECK(rlibzfs_load_encryption_key(zfs, &args) == -1);
	FAILED(RLIBZFS_E_KEY_LOADED, EEXIST);
	WORKS(rlibzfs_unload_encryption_key(zfs, ENC) == 0);
	value_is(ENC, "keystatus", "unavailable");
	CHECK(rlibzfs_unload_encryption_key(zfs, ENC) == -1);
	FAILED(RLIBZFS_E_KERNEL_FAILED, EACCES);

	CHECK(is_key(zfs, &args));
	args.key = hex;
	CHECK(!is_key(zfs, &args));
	CHECK(rlibzfs_load_encryption_key(zfs, &args) == -1);
	FAILED(RLIBZFS_E_KERNEL_FAILED, EACCES);
	args.key_size = 31;
	CHECK(!is_key(zfs, &args));
	CHECK(rlibzfs_load_encryption_key(zfs, &args) == -1);
	FAILED(RLIBZFS_E_KEY_RAW_LENGTH, EINVAL);
	args.key = NULL;
	args.key_size = 0;
	CHECK(rlibzfs_load_encryption_key(zfs, &args) == -1);
	FAILED(RLIBZFS_E_KEY_NOT_GIVEN, EINVAL);

	args.key = raw;
	args.key_size = 32;
	WORKS(rlibzfs_load_encryption_key(zfs, &args) == 0);
	value_is(ENC, "keystatus", "available");
}

/* Deriving a key from a passphrase takes seconds, so only one is derived. */
static void
test_change(struct rlibzfs *zfs)
{
	struct rlibzfs_change_encryption_key_args change = {
		.resource = ENC,
		.encryption = { .format = RLIBZFS_KEY_FORMAT_HEX, .location = KEY_URI },
	};
	struct rlibzfs_load_encryption_key_args load = { .resource = ENC };

	free(output("echo %s >" KEY_FILE, hex));
	WORKS(rlibzfs_change_encryption_key(zfs, &change) == 0);
	value_is(ENC, "keyformat", "hex");
	value_is(ENC, "keylocation", KEY_URI);
	WORKS(rlibzfs_unload_encryption_key(zfs, ENC) == 0);
	WORKS(rlibzfs_load_encryption_key(zfs, &load) == 0);
	value_is(ENC, "keystatus", "available");

	change.encryption = (struct rlibzfs_new_encryption){
		.format = RLIBZFS_KEY_FORMAT_PASSPHRASE, .key = "correct horse battery", .key_size = 21,
	};
	WORKS(rlibzfs_change_encryption_key(zfs, &change) == 0);
	value_is(ENC, "keyformat", "passphrase");
	value_is(ENC, "keylocation", "prompt");
	value_is(ENC, "pbkdf2iters", "1300000");
}

static void
test_inherit(struct rlibzfs *zfs)
{
	const struct rlibzfs_new_encryption encryption = {
		.format = RLIBZFS_KEY_FORMAT_HEX, .key = hex, .key_size = 64,
	};
	const struct rlibzfs_create_resource_args args = {
		.name = ENC "/child", .kind = RLIBZFS_TYPE_FILESYSTEM, .encryption = &encryption,
	};

	WORKS(rlibzfs_create_resource(zfs, &args) == 0);
	value_is(ENC "/child", "encryptionroot", ENC "/child");
	value_is(ENC "/child", "keylocation", "prompt");
	WORKS(rlibzfs_inherit_encryption_key(zfs, ENC "/child") == 0);
	value_is(ENC "/child", "encryptionroot", ENC);
	CHECK(rlibzfs_inherit_encryption_key(zfs, POOL) == -1);
	FAILED(RLIBZFS_E_KEY_ROOT_DATASET, EINVAL);
}

void
test_keys(struct rlibzfs *zfs)
{
	const struct rlibzfs_new_encryption encryption = {
		.format = RLIBZFS_KEY_FORMAT_RAW, .key = raw, .key_size = 32,
	};
	const struct rlibzfs_new_prop cipher = { .name = "encryption", .text = "aes-128-ccm" };
	const struct rlibzfs_create_resource_args args = {
		.name = ENC, .kind = RLIBZFS_TYPE_FILESYSTEM, .props = &cipher, .num_props = 1, .encryption = &encryption,
	};

	WORKS(rlibzfs_create_resource(zfs, &args) == 0);
	value_is(ENC, "encryption", "aes-128-ccm");
	value_is(ENC, "keyformat", "raw");
	test_load(zfs);
	test_change(zfs);
	test_inherit(zfs);
	free(output("zfs destroy -r " ENC));
}
