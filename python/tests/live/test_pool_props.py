# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The properties, features and statistics of pools."""

import errno

from helpers import MIB, Pools, refused, run, write
import pytest

from truenas_rlibzfs import (
    Code,
    FeatureState,
    Health,
    PoolFeature,
    PoolStatus,
    PropertySet,
    Source,
    Zfs,
    property_set_names,
)


def test_reading(zfs: Zfs, pools: Pools) -> None:
    name, other = pools.create("mirror:2"), pools.create()
    pool = zfs.pool(name=name, props=["guid", "size"])
    assert pool.props.keys() == {"guid", "size"}
    assert pool.props["guid"].number == pool.guid
    assert zfs.pool(name=name).props == {}
    listed = {pool.name: pool for pool in zfs.pools(props=["size"])}
    assert listed[name].props["size"] == pool.props["size"]
    assert listed[name].guid != listed[other].guid
    assert [zfs.pool_exists(name) for name in (name, other, "nosuch")] == [True, True, False]
    with refused(errnum=errno.ENOENT):
        zfs.pool(name="nosuch")


def test_space_by_class(zfs: Zfs, pools: Pools) -> None:
    pool = pools.create("mirror:2 special mirror:2 log mirror:2")
    props = zfs.pool(name=pool, props=property_set_names(PropertySet.POOL_SPACE)).props
    sizes = {name: props[f"class_{name}_size"].number or 0 for name in ("normal", "special", "dedup", "log")}
    assert sizes["dedup"] == 0
    assert min(sizes["normal"], sizes["special"], sizes["log"]) > 64 * MIB
    assert props["size"].number == sizes["normal"] + sizes["special"]


def test_property_sets(zfs: Zfs, pools: Pools) -> None:
    settable, readonly, space, by_class = (
        set(property_set_names(which))
        for which in (PropertySet.POOL, PropertySet.POOL_READONLY, PropertySet.POOL_SPACE, PropertySet.POOL_CLASS_SPACE)
    )
    assert by_class < space < readonly
    assert settable.isdisjoint(readonly)
    props = zfs.pool(name=pools.create(), props=settable | readonly).props
    unset = {"bootfs", "cachefile", "comment"}
    assert readonly | (settable - unset) <= props.keys() <= readonly | settable
    assert {props[prop].source for prop in readonly} == {Source.NONE}


def test_changing(zfs: Zfs, pools: Pools) -> None:
    name = pools.create()
    zfs.set_pool_properties(pool=name, props={"comment": "a b", "autotrim": "on", "autoexpand": "on"})
    zfs.set_pool_properties(pool=name, props={"autotrim": "off", "user:a": "1", "user:b": "2"})
    zfs.set_pool_properties(pool=name, props={"user:a": "3", "comment": ""})
    pool = zfs.pool(name=name, props=["comment", "autotrim", "autoexpand"], user_props=True)
    values = {prop: (value.text, value.source) for prop, value in pool.props.items()}
    assert values.pop("comment")[0] in (None, "")
    assert values == {
        "autotrim": ("off", Source.DEFAULT),
        "autoexpand": ("on", Source.LOCAL),
        "user:a": ("3", Source.LOCAL),
        "user:b": ("2", Source.LOCAL),
    }


@pytest.mark.parametrize(
    ("prop", "value", "code"),
    [
        ("health", "ONLINE", Code.PROPERTY_READONLY),
        ("size", 1, Code.PROPERTY_READONLY),
        ("nosuch", "x", Code.PROPERTY_UNKNOWN),
        ("autotrim", "sometimes", Code.PROPERTY_NO_SUCH_VALUE),
        ("comment", 1, Code.PROPERTY_NEEDS_TEXT),
        ("ashift", "12", Code.PROPERTY_NEEDS_NUMBER),
        ("ashift", 99, Code.PROPERTY_BAD_VALUE),
        ("user:", "x" * 9000, Code.PROPERTY_TOO_LONG),
    ],
)
def test_changes_that_are_refused(zfs: Zfs, pools: Pools, prop: str, value: str | int, code: Code) -> None:
    name = pools.create()
    with refused(code=code, subject=prop):
        zfs.set_pool_properties(pool=name, props={"autoexpand": "on", prop: value})
    assert zfs.pool(name=name, props=["autoexpand"]).props["autoexpand"].text == "off"


def test_supported_features(zfs: Zfs, pools: Pools) -> None:
    features = {feature.name: feature for feature in zfs.supported_pool_features()}
    states = zfs.pool(name=pools.create()).features
    assert features.keys() == {name for name, state in states.items() if state != FeatureState.DISABLED}
    assert features["async_destroy"] == PoolFeature(
        guid="com.delphix:async_destroy",
        name="async_destroy",
        description="Destroy filesystems asynchronously.",
        readonly_compatible=True,
        required_for_mos=False,
        activate_on_enable=False,
        per_dataset=False,
    )
    assert features["lz4_compress"].activate_on_enable and not features["lz4_compress"].required_for_mos
    assert features["large_blocks"].per_dataset and not features["large_blocks"].required_for_mos


def test_enabling_features(zfs: Zfs, pools: Pools) -> None:
    off = ["edonr", "zstd_compress", "draid"]
    name = pools.create(disabled_features=off)
    pool = zfs.pool(name=name)
    assert (pool.health, pool.status) == (Health.ONLINE, PoolStatus.FEAT_DISABLED)
    zfs.set_pool_properties(pool=name, features=["edonr"])
    features = zfs.pool(name=name).features
    assert [features[feature] for feature in off] == [
        FeatureState.ENABLED,
        FeatureState.DISABLED,
        FeatureState.DISABLED,
    ]
    with refused(errnum=errno.EINVAL):
        zfs.set_pool_properties(pool=name, features=["nosuch"])

    planned = zfs.upgrade_pool(pool=name, dry_run=True)
    assert (planned.feature_flags, sorted(planned.features)) == (False, ["draid", "zstd_compress"])
    assert zfs.pool(name=name).status == PoolStatus.FEAT_DISABLED
    assert zfs.upgrade_pool(pool=name) == planned
    pool = zfs.pool(name=name)
    assert pool.status == PoolStatus.OK
    assert FeatureState.DISABLED not in pool.features.values()
    assert zfs.upgrade_pool(pool=name) == (False, ())


@pytest.mark.parametrize(
    ("percentage", "older_than_days", "code"),
    [
        (0, 0, Code.CALL_ARGUMENT),
        (10, 1, Code.CALL_ARGUMENT),
        (101, 0, Code.POOL_PRUNE_AMOUNT),
        (0, 1_000_000, Code.POOL_PRUNE_AMOUNT),
    ],
)
def test_pruning_no_such_part_of_the_dedup_table(
    zfs: Zfs, pools: Pools, percentage: int, older_than_days: int, code: Code
) -> None:
    with refused(code=code):
        zfs.prune_dedup_table(pool=pools.create(), percentage=percentage, older_than_days=older_than_days)


@pytest.mark.parametrize(
    ("amount", "unit", "sent"), [({"older_than_days": 14}, 1, 14 * 86400), ({"percentage": 14}, 2, 14)]
)
def test_pruning_the_wrong_part_of_the_dedup_table(
    zfs: Zfs, pools: Pools, amount: dict[str, int], unit: int, sent: int
) -> None:
    name = pools.create()
    zfs.prune_dedup_table(pool=name, **amount)
    request = run("zpool", "history", "-i", name).partition(" ioctl zpool_ddt_prune\n")[2]
    assert f"ddt_prune_unit: {unit}\n" in request
    assert f"ddt_prune_amount: {sent}\n" in request


def test_io_statistics(zfs: Zfs, pools: Pools) -> None:
    name, other = pools.create("mirror:2", mount=True), pools.create()
    before, idle = zfs.pool(name=name, io_stats=True), zfs.pool(name=other, io_stats=True)
    write(pools.root / name, 4 * MIB)
    zfs.sync_pool(name)
    after = zfs.pool(name=name, io_stats=True)

    assert before.stats is not None and after.stats is not None
    assert after.stats.bytes[2] - before.stats.bytes[2] >= 4 * MIB
    assert after.stats.timestamp > before.stats.timestamp
    assert before.io_stats is not None and after.io_stats is not None
    [mirror] = after.vdevs
    for io_stats in (after.io_stats, mirror.io_stats, *(disk.io_stats for disk in mirror.children)):
        assert io_stats is not None
        assert len(io_stats.write_total_wait) == len(io_stats.scrub.queue_wait) == 37
        assert len(io_stats.async_write.individual_sizes) == 25
        assert sum(io_stats.write_total_wait) > 0
    grew = [new - old for new, old in zip(after.io_stats.write_total_wait, before.io_stats.write_total_wait)]
    assert min(grew) >= 0 and max(grew) > 0
    sizes = after.io_stats.async_write.individual_sizes, after.io_stats.async_write.aggregated_sizes
    assert sum(sizes[0]) + sum(sizes[1]) > 0

    assert idle.io_stats != after.io_stats
    assert zfs.pool(name=name).io_stats is None
    [listed] = [pool for pool in zfs.pools(io_stats=True) if pool.name == name]
    assert listed.vdevs[0].children[0].io_stats is not None
