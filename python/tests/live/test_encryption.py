# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Encryption keys."""

import errno
from pathlib import Path

from helpers import Pools, refused, write
import pytest

from truenas_rlibzfs import Code, EncryptionInfo, KeyFormat, NewEncryption, PropertySet, Zfs, property_set_names

KEYS = {
    KeyFormat.HEX: b"0123456789abcdef" * 4,
    KeyFormat.RAW: bytes(range(32)),
}
KEY, OTHER = KEYS[KeyFormat.RAW], bytes(32)


def raw(key: bytes) -> NewEncryption:
    return NewEncryption(format=KeyFormat.RAW, key=key)


@pytest.fixture
def encrypted(zfs: Zfs, fs: str) -> str:
    """An encryption root whose key is `KEY` and is loaded."""
    name = f"{fs}/encrypted"
    zfs.create_resource(name=name, encryption=raw(KEY))
    return name


def info(zfs: Zfs, name: str) -> EncryptionInfo:
    encryption = zfs.resource(name=name, encryption=True).encryption
    assert encryption is not None
    return encryption


@pytest.mark.parametrize("key_format", [KeyFormat.HEX, KeyFormat.RAW])
def test_encryption_root(zfs: Zfs, fs: str, key_format: KeyFormat) -> None:
    name, key = f"{fs}/encrypted", KEYS[key_format]
    zfs.create_resource(name=name, encryption=NewEncryption(format=key_format, key=key))
    zfs.create_resource(name=f"{name}/child")
    root = EncryptionInfo(encryption_root=name, is_root=True, key_location="prompt", key_loaded=True)
    assert info(zfs, name) == root
    assert info(zfs, f"{name}/child") == root._replace(is_root=False, key_location=None)
    assert zfs.resource(name=fs, encryption=True).encryption is None
    assert zfs.resource(name=name).encryption is None
    props = zfs.resource(name=name, props=property_set_names(PropertySet.ENCRYPTION)).props
    assert (props["encryption"].text, props["keystatus"].text) == ("aes-256-gcm", "available")

    zfs.unload_encryption_key(name)
    assert not info(zfs, name).key_loaded
    assert zfs.check_encryption_key(resource=name, key=key)
    assert not zfs.check_encryption_key(resource=name, key=key[::-1])
    assert not info(zfs, name).key_loaded
    with refused(errnum=errno.EACCES):
        zfs.load_encryption_key(resource=name, key=key[::-1])
    zfs.load_encryption_key(resource=name, key=bytearray(key))
    assert info(zfs, name).key_loaded and info(zfs, f"{name}/child").key_loaded


def test_passphrase(zfs: Zfs, fs: str) -> None:
    name, passphrase = f"{fs}/encrypted", b"a passphrase"
    zfs.create_resource(name=name, encryption=NewEncryption(format=KeyFormat.PASSPHRASE, key=passphrase))
    props = zfs.resource(name=name, props=["keyformat", "pbkdf2iters"]).props
    assert (props["keyformat"].text, props["pbkdf2iters"].number) == ("passphrase", 1_300_000)
    zfs.unload_encryption_key(name)
    zfs.load_encryption_key(resource=name, key=passphrase)
    assert info(zfs, name).key_loaded


def test_encrypted_pool(zfs: Zfs, pools: Pools) -> None:
    name = pools.create(encryption=raw(KEY), mount=True)
    assert info(zfs, name).is_root
    zfs.export_pool(name=name, unmount=True)
    zfs.import_pool(pool=name, paths=[str(pools.directory)], props={"altroot": str(pools.root)})
    assert not info(zfs, name).key_loaded
    zfs.load_encryption_key(resource=name, key=KEY)
    assert zfs.mount_resource(resource=name) == (name,)


def test_key_that_is_in_use(zfs: Zfs, encrypted: str) -> None:
    zfs.mount_resource(resource=encrypted)
    mount_point = Path(zfs.resource(name=encrypted, mount_point=True).mount_point or "")
    data = write(mount_point, 1000)
    with refused(errnum=errno.EBUSY):
        zfs.unload_encryption_key(encrypted)
    zfs.unmount_resource(resource=encrypted)
    assert info(zfs, encrypted).key_loaded
    zfs.mount_resource(resource=encrypted)
    zfs.unmount_resource(resource=encrypted, unload_key=True)
    assert not info(zfs, encrypted).key_loaded
    with refused(code=Code.KEY_NOT_LOADED):
        zfs.mount_resource(resource=encrypted)
    zfs.load_encryption_key(resource=encrypted, key=KEY)
    zfs.mount_resource(resource=encrypted)
    assert (mount_point / "data").read_bytes() == data


def test_changing_the_key(zfs: Zfs, encrypted: str, tmp_path: Path) -> None:
    zfs.change_encryption_key(resource=encrypted, encryption=raw(OTHER))
    assert not zfs.check_encryption_key(resource=encrypted, key=KEY)
    assert zfs.check_encryption_key(resource=encrypted, key=OTHER)

    file = tmp_path / "key"
    file.write_bytes(KEYS[KeyFormat.HEX])
    location = f"file://{file}"
    zfs.change_encryption_key(resource=encrypted, encryption=NewEncryption(format=KeyFormat.HEX, location=location))
    assert info(zfs, encrypted).key_location == location
    zfs.unload_encryption_key(encrypted)
    with refused(errnum=errno.EACCES):
        zfs.change_encryption_key(resource=encrypted, encryption=raw(OTHER))
    assert zfs.check_encryption_key(resource=encrypted)
    zfs.mount_resource(resource=encrypted, load_key=True)
    zfs.unmount_resource(resource=encrypted, unload_key=True)
    moved = file.rename(tmp_path / "moved")
    with refused(code=Code.KEY_FILE):
        zfs.load_encryption_key(resource=encrypted)
    zfs.load_encryption_key(resource=encrypted, location=f"file://{moved}")
    assert info(zfs, encrypted).key_location == location


def test_key_file(zfs: Zfs, fs: str, tmp_path: Path) -> None:
    name, file, copy = f"{fs}/encrypted", tmp_path / "key", tmp_path / "copy"
    for path in (file, copy):
        path.write_bytes(KEY)
    location, elsewhere = f"file://{file}", f"file://{copy}"
    zfs.create_resource(name=name, encryption=NewEncryption(format=KeyFormat.RAW, location=location))
    assert info(zfs, name).key_location == location

    zfs.unload_encryption_key(name)
    file.write_bytes(OTHER)
    assert not zfs.check_encryption_key(resource=name)
    with refused(errnum=errno.EACCES):
        zfs.load_encryption_key(resource=name)
    assert zfs.check_encryption_key(resource=name, location=elsewhere)
    with refused(code=Code.CALL_ARGUMENT, subject="location"):
        zfs.load_encryption_key(resource=name, key=KEY, location=elsewhere)
    zfs.load_encryption_key(resource=name, location=elsewhere)
    assert info(zfs, name).key_loaded


def test_inheriting_the_key(zfs: Zfs, encrypted: str) -> None:
    child = f"{encrypted}/child"
    zfs.create_resource(name=child, encryption=raw(OTHER))
    assert info(zfs, child).is_root
    zfs.inherit_encryption_key(child)
    assert (info(zfs, child).encryption_root, info(zfs, child).is_root) == (encrypted, False)
    with refused(errnum=errno.EACCES):
        zfs.unload_encryption_key(child)


def test_unencrypted_filesystem(zfs: Zfs, fs: str) -> None:
    with refused(code=Code.KEY_NOT_ENCRYPTED):
        zfs.load_encryption_key(resource=fs, key=OTHER)
    with refused(errnum=errno.EINVAL):
        zfs.change_encryption_key(resource=fs, encryption=raw(OTHER))


@pytest.mark.parametrize(
    ("encryption", "code"),
    [
        (NewEncryption(format=KeyFormat.PASSPHRASE, key=b"short"), Code.KEY_PASSPHRASE_LENGTH),
        (NewEncryption(format=KeyFormat.PASSPHRASE, key=b"nul\0nul\0nul"), Code.KEY_NUL_IN_PASSPHRASE),
        (
            NewEncryption(format=KeyFormat.PASSPHRASE, key=b"long enough", pbkdf2_iterations=100_000),
            Code.KEY_TOO_FEW_ITERATIONS,
        ),
        (NewEncryption(format=KeyFormat.HEX, key=b"0123"), Code.KEY_BAD_HEX),
        (NewEncryption(format=KeyFormat.HEX, key=b"x" * 64), Code.KEY_BAD_HEX),
        (raw(b"0123"), Code.KEY_RAW_LENGTH),
        (NewEncryption(format=KeyFormat.RAW, key=KEY, location="file:///tmp/key"), Code.CALL_ARGUMENT),
        (NewEncryption(format=KeyFormat.RAW), Code.CALL_ARGUMENT),
        (NewEncryption(format=KeyFormat.RAW, location="prompt"), Code.KEY_UNSUPPORTED_LOCATION),
        (NewEncryption(format=KeyFormat.RAW, location="/tmp/key"), Code.KEY_UNSUPPORTED_LOCATION),
        (NewEncryption(format=KeyFormat.RAW, location="file:/tmp/key"), Code.KEY_UNSUPPORTED_LOCATION),
        (NewEncryption(format=KeyFormat.RAW, location="ftp://host/key"), Code.KEY_UNSUPPORTED_LOCATION),
        (NewEncryption(format=KeyFormat.RAW, location="file:///nosuch"), Code.KEY_FILE),
    ],
)
def test_key_that_is_refused(zfs: Zfs, fs: str, encryption: NewEncryption, code: Code) -> None:
    with refused(code=code):
        zfs.create_resource(name=f"{fs}/encrypted", encryption=encryption)
    assert not zfs.resource_exists(f"{fs}/encrypted")


def test_key_properties_among_the_others(zfs: Zfs, fs: str) -> None:
    with refused(code=Code.PROPERTY_GIVEN_BY_ARGS, subject="keyformat"):
        zfs.create_resource(name=f"{fs}/a", props={"keyformat": "raw"}, encryption=raw(KEY))
    with refused(code=Code.PROPERTY_BAD_VALUE, subject="encryption"):
        zfs.create_resource(name=f"{fs}/a", props={"encryption": "aes-128-ccm"})
    zfs.create_resource(name=f"{fs}/a", props={"encryption": "aes-128-ccm"}, encryption=raw(KEY))
    assert zfs.resource(name=f"{fs}/a", props=["encryption"]).props["encryption"].text == "aes-128-ccm"
