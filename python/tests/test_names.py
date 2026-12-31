# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The names that pools and resources can have."""

import pytest

from truenas_rlibzfs import Code, Type, ZfsError, check_pool_name, check_resource_name


def refused(name: str, kind: Type | None = None) -> None:
    with pytest.raises(ZfsError) as caught:
        if kind is None:
            check_pool_name(name)
        else:
            check_resource_name(name=name, kind=kind)
    assert caught.value.code == (Code.POOL_BAD_NAME if kind is None else Code.RESOURCE_BAD_NAME)
    assert caught.value.subject == name


@pytest.mark.parametrize("name", ["tank", "Tank-1_2.3:4", "a b", "x" * 200])
def test_pool_names(name: str) -> None:
    check_pool_name(name)


@pytest.mark.parametrize(
    "name", ["", "1tank", "-tank", "tank/a", "tank@a", "ta%nk", "tänk", "tank ", "mirror", "raidz1", "log", "x" * 256]
)
def test_names_that_no_pool_has(name: str) -> None:
    refused(name)


@pytest.mark.parametrize(
    ("name", "kind"),
    [
        ("tank", Type.FILESYSTEM),
        ("tank/a b/-c_.:", Type.FILESYSTEM),
        ("tank/" + "x" * 250, Type.FILESYSTEM),
        ("tank/vol", Type.VOLUME),
        ("tank@a", Type.SNAPSHOT),
        ("tank/a@b c", Type.SNAPSHOT),
        ("tank/a#b", Type.BOOKMARK),
    ],
)
def test_resource_names(name: str, kind: Type) -> None:
    check_resource_name(name=name, kind=kind)


@pytest.mark.parametrize(
    ("name", "kind"),
    [
        ("", Type.FILESYSTEM),
        ("/tank", Type.FILESYSTEM),
        ("tank/", Type.FILESYSTEM),
        ("tank//a", Type.FILESYSTEM),
        ("tank/./a", Type.FILESYSTEM),
        ("tank/../a", Type.FILESYSTEM),
        ("tank/a ", Type.FILESYSTEM),
        ("tank/FOO\uf022BAR", Type.FILESYSTEM),
        ("tank/a@b", Type.FILESYSTEM),
        ("tank/" + "x" * 251, Type.FILESYSTEM),
        ("tank/a@b", Type.VOLUME),
        ("tank/a", Type.SNAPSHOT),
        ("tank/a@", Type.SNAPSHOT),
        ("tank/a@b@c", Type.SNAPSHOT),
        ("tank/a@b/c", Type.SNAPSHOT),
        ("tank/a#b", Type.SNAPSHOT),
        ("tank/a@b", Type.BOOKMARK),
    ],
)
def test_names_that_no_resource_of_the_kind_has(name: str, kind: Type) -> None:
    refused(name, kind)
