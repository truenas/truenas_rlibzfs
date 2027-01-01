# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Compares what is read with what the zfs and zpool commands print, on the pools of tools/fixture.sh."""

from collections.abc import Callable
import json
import os
from typing import Any

from helpers import run
import pytest

from truenas_rlibzfs import (
    Prop,
    PropertySet,
    ScanFunc,
    ScanState,
    ScanStats,
    ValueType,
    Vdev,
    VdevAux,
    VdevClass,
    VdevState,
    Zfs,
    property_set_names,
)

POOL = os.environ.get("TRUENAS_RLIBZFS_TEST_POOL", "")
RATIOS = ("compressratio", "refcompressratio")


@pytest.fixture
def fixture_pools() -> list[str]:
    names = run("zpool", "list", "-H", "-o", "name").split()
    return [name for name in names if name == POOL or name.startswith(f"{POOL}-")]


def literal(name: str, prop: Prop) -> str:
    """A value as `zfs get -p` prints it."""
    if prop.text is not None:
        return {"on": "yes", "off": "no"}[prop.text] if name == "mounted" else prop.text
    if prop.number is not None:
        return f"{prop.number / 100:.2f}" if name in RATIOS else str(prop.number)
    return ",".join(prop.names or map(str, prop.guids)) or ("" if prop.value_type == ValueType.NAMES else "none")


def state(vdev: Vdev) -> str:
    """The state of a vdev as `zpool status -j` prints it, which has words of its own for a hot spare."""
    assert vdev.stats is not None
    if vdev.vdev_class == VdevClass.SPARE:
        return "INUSE" if vdev.stats.aux == VdevAux.SPARED else "AVAIL"
    return "ONLINE" if vdev.stats.state == VdevState.HEALTHY else VdevState(vdev.stats.state).name


def layout(vdevs: tuple[Vdev, ...], wanted: VdevClass) -> dict[str, Any]:
    """The vdevs of a class as `zpool status -j` has them, by name."""
    out = {}
    for vdev in vdevs:
        if vdev.vdev_class == wanted:
            assert vdev.stats is not None
            errors = vdev.stats.read_errors, vdev.stats.write_errors, vdev.stats.checksum_errors
            beneath = layout(vdev.children, VdevClass.NONE)
            out[vdev.name] = vdev.vdev_type, vdev.guid, vdev.path, state(vdev), errors, beneath
    return out


def printed(vdevs: dict[str, Any]) -> dict[str, Any]:
    """The same of what `zpool status -j` printed."""
    out = {}
    for name, vdev in vdevs.items():
        errors = tuple(int(vdev.get(f"{kind}_errors", 0)) for kind in ("read", "write", "checksum"))
        beneath = printed(vdev.get("vdevs", {}))
        out[name] = vdev["vdev_type"], int(vdev["guid"]), vdev.get("path"), vdev["state"], errors, beneath
    return out


def scan_as_printed(scan: ScanStats) -> dict[str, Any]:
    return {
        "function": ScanFunc(scan.func).name,
        "state": ScanState(scan.state).name,
        "start_time": scan.start_time,
        "end_time": scan.end_time,
        "to_examine": scan.to_examine,
        "examined": scan.examined,
        "skipped": scan.skipped,
        "processed": scan.processed,
        "errors": scan.errors,
        "bytes_per_scan": scan.pass_exam,
        "issued_bytes_per_scan": scan.pass_issued,
        "issued": scan.issued,
    }


def same[T](ours: Callable[[], dict[str, T]], cli: Callable[[], dict[str, T]]) -> None:
    """Compares a read with what a command prints before and after it, since ZFS can still free space."""
    run("zpool", "sync", POOL)
    before, read, after = cli(), ours(), cli()
    assert len(read) > 0
    assert read.keys() == after.keys()
    for name, value in read.items():
        assert value in (before[name], after[name]), name


def test_properties(zfs: Zfs) -> None:
    names = {"clones", "defer_destroy", "userrefs"}
    for which in PropertySet.FILESYSTEM, PropertySet.VOLUME, PropertySet.FILESYSTEM_SNAPSHOT:
        names.update(property_set_names(which))

    def ours() -> dict[str, tuple[str, str, str | None]]:
        return {
            f"{resource.name} {name}": (literal(name, prop), prop.source.name, prop.source_name)
            for resource in zfs.walk_resources(root=POOL, props=names, user_props=True, snapshots=True)
            for name, prop in resource.props.items()
        }

    def cli() -> dict[str, tuple[str, str, str | None]]:
        out = json.loads(run("zfs", "get", "-rpj", "-t", "filesystem,volume,snapshot", "all", POOL))
        return {
            f"{resource} {name}": (prop["value"], source["type"], source["data"] if source["data"] != "-" else None)
            for resource, got in out["datasets"].items()
            for name, prop in got["properties"].items()
            for source in [prop["source"]]
        }

    same(ours, cli)


def test_pools(zfs: Zfs, fixture_pools: list[str]) -> None:
    seen = set()
    for name in fixture_pools:
        cli = json.loads(run("zpool", "status", "-jpPL", "--json-int", name))["pools"][name]
        pool = zfs.pool(name=name)
        assert (pool.name, pool.guid, pool.health.name) == (name, cli["pool_guid"], cli["state"])
        assert (pool.reason or "").split() == cli.get("status", "").split(), name
        assert (pool.action or "").split() == cli.get("action", "").split(), name
        assert (pool.error_count or 0) == int(cli["error_count"]), name
        assert layout(pool.vdevs, VdevClass.STORAGE) == printed(cli["vdevs"][name]["vdevs"])
        groups = {
            "logs": layout(pool.vdevs, VdevClass.LOG),
            "special": layout(pool.vdevs, VdevClass.SPECIAL),
            "dedup": layout(pool.vdevs, VdevClass.DEDUP),
            "l2cache": layout(pool.l2cache, VdevClass.CACHE),
            "spares": layout(pool.spares, VdevClass.SPARE),
        }
        for group, vdevs in groups.items():
            assert vdevs == printed(cli.get(group, {})), (name, group)
        scan = cli.get("scan_stats", {})
        if "function" in scan:
            assert pool.scan is not None
            assert scan_as_printed(pool.scan).items() <= scan.items(), name
            seen.add("scan")
        for kind, stats in (
            ("removal", pool.removal),
            ("checkpoint", pool.checkpoint),
            ("raidz_expand", pool.raidz_expand),
        ):
            if shown := cli.get(f"{kind}_stats"):
                assert stats is not None and stats.start_time == shown["start_time"], (name, kind)
                seen.add(kind)
    assert seen == {"scan", "removal", "checkpoint", "raidz_expand"}


def test_pool_properties_and_features(zfs: Zfs, fixture_pools: list[str]) -> None:
    names = ("altroot", "ashift", "autotrim", "comment", "compatibility", "failmode", "guid", "user:note")
    for name in fixture_pools:
        shown = json.loads(run("zpool", "get", "-jp", "all", name))["pools"][name]["properties"]
        pool = zfs.pool(name=name, props=[name for name in names if ":" not in name], user_props=True)
        assert {f"feature@{feature}": state.name.lower() for feature, state in pool.features.items()} == {
            key: prop["value"] for key, prop in shown.items() if key.startswith("feature@")
        }, name
        for key in shown.keys() & names:
            value, source = shown[key]["value"], shown[key]["source"]["type"]
            if prop := pool.props.get(key):
                assert (prop.text or str(prop.number), prop.source.name) == (value, source), (name, key)
            else:
                assert value == "-", (name, key)


def test_error_log(zfs: Zfs) -> None:
    lines = run("zpool", "status", "-v", f"{POOL}-errors").splitlines()
    first = next(number for number, line in enumerate(lines) if line.startswith("errors:"))
    printed = [line.strip() for line in lines[first + 1 :] if line.strip()]
    assert len(printed) > 2
    assert sorted(zfs.error_log(f"{POOL}-errors")) == sorted(printed)


def test_disk_named_unlike_its_device(zfs: Zfs, tmp_path_factory: pytest.TempPathFactory) -> None:
    directory = tmp_path_factory.mktemp("disk")
    image, link, name = directory / "image", directory / "link", f"pytest-{os.getpid()}-disk"
    run("truncate", "-s", "128M", str(image))
    disk = run("losetup", "--find", "--show", str(image)).strip()
    try:
        link.symlink_to(disk)
        zfs.create_pool(name=name, storage=[str(link)])
        assert [(vdev.name, vdev.path) for vdev in zfs.pool(name=name).vdevs] == [(disk, str(link))]
        zfs.destroy_pool(name=name)
    finally:
        run("losetup", "--detach", disk)
