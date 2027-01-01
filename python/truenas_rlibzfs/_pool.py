# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Pools."""

from __future__ import annotations

from collections.abc import Callable, Iterable, Sequence
import ctypes
from dataclasses import dataclass
import errno
from typing import TYPE_CHECKING, NamedTuple

from . import abi
from ._call import (
    Handle,
    Listing,
    NewProps,
    Prop,
    ZfsError,
    fields,
    from_c,
    given_names,
    given_props,
    last_error,
    names,
    number,
    optional,
    optional_to_c,
    props,
    to_c,
    unsigned,
)
from ._key import NewEncryption, given_encryption
from ._vdev import Vdev, VdevIoStats, VdevStats, io_stats, vdev_stats, vdevs
from .abi import Area, FeatureState, Health, PoolScan, PoolStatus, PoolTrim, VdevLayout, WaitActivity

if TYPE_CHECKING:
    from ctypes import _Pointer


@dataclass(frozen=True, slots=True, kw_only=True)
class NewDevice:
    """A device for a vdev. A path alone stands for a disk or partition."""

    path: str
    """Its absolute path."""
    is_file: bool = False
    """Whether it is a file, which has to exist, rather than a disk or a partition."""


@dataclass(frozen=True, slots=True, kw_only=True)
class NewVdev:
    """A top-level vdev to create. A device alone stands for one that consists of it."""

    layout: VdevLayout
    """How it uses its devices."""
    devices: Sequence[str | NewDevice]
    """Its devices."""
    draid_data: int = 0
    """For a dRAID only, how many devices of a redundancy group hold data, or 0 for what the devices leave after the
    parity and the spares, at most 8.
    """
    draid_spares: int = 0
    """For a dRAID only, how many distributed spares it has, at most 100."""


class ScanStats(NamedTuple):
    """The last or current scrub or resilver. The times are in seconds since the epoch."""

    func: int
    """What it does: a `ScanFunc`, or a number that only a newer ZFS module has."""
    state: int
    """How far it got: a `ScanState`, or a number that only a newer ZFS module has."""
    percent_done: float | None
    """How much of a running one is done, in percent."""
    start_time: int
    """When it started."""
    end_time: int
    """When it ended."""
    to_examine: int
    """Bytes that it has to scan."""
    examined: int
    """Bytes that it found."""
    skipped: int
    """Bytes that it skipped."""
    processed: int
    """Bytes that it repaired or resilvered."""
    errors: int
    """Errors that it met."""
    pass_exam: int
    """Bytes that it found in the current pass."""
    pass_start: int
    """When the current pass started."""
    pass_scrub_pause: int
    """When a paused scrub was paused, or 0."""
    pass_scrub_spent_paused: int
    """Seconds that the scrub was paused in the current pass."""
    pass_issued: int
    """Bytes issued in the current pass."""
    issued: int
    """Bytes issued."""
    error_scrub_func: int
    """What the last error scrub did: a `ScanFunc`, or a number that only a newer ZFS module has."""
    error_scrub_state: int
    """How far the error scrub got: a `ScanState`, or a number that only a newer ZFS module has."""
    error_scrub_start: int
    """When the error scrub started."""
    error_scrub_end: int
    """When the error scrub ended."""
    error_scrub_examined: int
    """Error blocks that the error scrub issued I/O for."""
    error_scrub_to_be_examined: int
    """Error blocks that are left to it."""
    pass_error_scrub_pause: int
    """When a paused error scrub was paused, or 0."""


class RemovalStats(NamedTuple):
    """The last or current removal of a top-level vdev. The times are in seconds since the epoch."""

    state: int
    """How far it got: a `ScanState`, or a number that only a newer ZFS module has."""
    removing_vdev: int
    """The id of the vdev."""
    start_time: int
    """When it started."""
    end_time: int
    """When it ended."""
    to_copy: int
    """Bytes that it has to copy."""
    copied: int
    """Bytes that it copied."""
    mapping_memory: int
    """Bytes of memory that the mappings of every removed vdev take."""


class CheckpointStats(NamedTuple):
    """The checkpoint of a pool."""

    state: int
    """Its state: a `CheckpointState`, or a number that only a newer ZFS module has."""
    start_time: int
    """When it was taken or its discard started, in seconds since the epoch."""
    space: int
    """Bytes that it holds."""


class RaidzExpandStats(NamedTuple):
    """The last or current expansion of a RAID-Z vdev. The times are in seconds since the epoch."""

    state: int
    """How far it got: a `ScanState`, or a number that only a newer ZFS module has."""
    expanding_vdev: int
    """The id of the vdev."""
    start_time: int
    """When it started."""
    end_time: int
    """When it ended."""
    to_reflow: int
    """Bytes that it has to move."""
    reflowed: int
    """Bytes that it moved."""
    waiting_for_resilver: bool
    """Whether it waits for a resilver."""


class Pool(NamedTuple):
    """An imported pool."""

    name: str
    """The name."""
    guid: int
    """The GUID."""
    errnum: int
    """Why the kernel could not open the pool, or 0."""
    health: Health
    """The health."""
    status: PoolStatus
    """The status that `zpool status` explains."""
    reason: str | None
    """Why the pool is called out, unless nothing is said of the status."""
    action: str | None
    """What to do about it."""
    error_count: int | None
    """How many entries the error log has, which `Zfs.error_log()` reads, unless the kernel could not open the pool."""
    props: dict[str, Prop]
    """The properties that were asked for and that it has. The name of a user property holds a colon."""
    features: dict[str, FeatureState]
    """The state of every feature that the library knows or the pool enabled."""
    stats: VdevStats | None
    """The statistics of all vdevs together, unless the kernel could not read them."""
    io_stats: VdevIoStats | None
    """The queues and histograms of all I/O, if they were asked for."""
    vdevs: tuple[Vdev, ...]
    """The top-level vdevs. Their classes tell those that store data from log, special and dedup vdevs."""
    spares: tuple[Vdev, ...]
    """The hot spares. One in use has `VdevAux.SPARED` as its `aux`."""
    l2cache: tuple[Vdev, ...]
    """The cache devices."""
    scan: ScanStats | None
    """The last or current scrub or resilver."""
    removal: RemovalStats | None
    """The last or current removal of a top-level vdev."""
    checkpoint: CheckpointStats | None
    """The checkpoint."""
    raidz_expand: RaidzExpandStats | None
    """The last or current expansion of a RAID-Z vdev."""


class PoolFeature(NamedTuple):
    """A pool feature that the loaded ZFS module supports."""

    guid: str
    """The GUID that pools record, such as `com.delphix:async_destroy`."""
    name: str
    """The name, by which `Pool.features` has its state."""
    description: str
    """What the feature does."""
    readonly_compatible: bool
    """Whether a module without the feature can import a pool in which it is active, read-only."""
    required_for_mos: bool
    """Whether the feature is needed to read the pool's meta object set."""
    activate_on_enable: bool
    """Whether enabling the feature activates it."""
    per_dataset: bool
    """Whether the resources that use the feature are what activate it."""


class ImportablePool(NamedTuple):
    """A pool that could be imported."""

    name: str
    """The name."""
    guid: int
    """The GUID, by which `Zfs.import_pool()` takes it."""
    state: int
    """A `PoolState`, which is `PoolState.DESTROYED` for a destroyed pool, or a number that only a newer ZFS module
    has.
    """
    hostid: int | None
    """The id of the host that last had it imported."""
    hostname: str | None
    """The name of that host."""
    health: Health
    """The health that it would have once it is imported."""
    status: PoolStatus
    """The status that `zpool import` explains."""
    reason: str | None
    """Why the pool is called out, unless nothing is said of the status."""
    action: str | None
    """What to do about it, and whether the pool can be imported."""
    vdevs: tuple[Vdev, ...]
    """The top-level vdevs."""
    spares: tuple[Vdev, ...]
    """The hot spares."""
    l2cache: tuple[Vdev, ...]
    """The cache devices."""


class PoolUpgrade(NamedTuple):
    """What an upgrade of a pool changes."""

    feature_flags: bool
    """Whether the pool moves from an old version to feature flags."""
    features: tuple[str, ...]
    """The names of the features that are enabled."""


def _feature(feature: abi.rlibzfs_pool_feature) -> PoolFeature:
    return PoolFeature(
        from_c(feature.guid),
        from_c(feature.name),
        from_c(feature.description),
        feature.readonly_compatible,
        feature.required_for_mos,
        feature.activate_on_enable,
        feature.per_dataset,
    )


def _scan(stats: abi.rlibzfs_scan_stats) -> ScanStats:
    scan = ScanStats(*fields(stats, ScanStats._fields))
    return scan._replace(percent_done=None) if stats.percent_done < 0 else scan


def _pool(pool: abi.rlibzfs_pool) -> Pool:
    config, status = pool.config.contents, pool.status.contents
    root = config.vdev_tree
    return Pool(
        from_c(pool.name),
        config.guid,
        pool.errnum,
        Health(pool.health),
        PoolStatus(status.status),
        optional(status.reason),
        optional(status.action),
        number(config.error_count),
        props(pool.props.contents) if pool.props else {},
        {from_c(feature.name): FeatureState(feature.state) for feature in pool.features[: pool.num_features]},
        vdev_stats(root.stats.contents) if root.stats else None,
        io_stats(root.io_stats.contents) if root.io_stats else None,
        vdevs(root.children, root.num_children),
        vdevs(config.spares, config.num_spares),
        vdevs(config.l2cache, config.num_l2cache),
        _scan(config.scan.contents) if config.scan else None,
        RemovalStats(*fields(config.removal.contents, RemovalStats._fields)) if config.removal else None,
        CheckpointStats(*fields(config.checkpoint.contents, CheckpointStats._fields)) if config.checkpoint else None,
        RaidzExpandStats(*fields(config.raidz_expand.contents, RaidzExpandStats._fields))
        if config.raidz_expand
        else None,
    )


def _importable(pool: abi.rlibzfs_importable_pool) -> ImportablePool:
    config, status = pool.config, pool.status
    return ImportablePool(
        from_c(pool.name),
        pool.guid,
        config.state,
        number(config.hostid),
        optional(config.hostname),
        Health(pool.health),
        PoolStatus(status.status),
        optional(status.reason),
        optional(status.action),
        vdevs(config.vdev_tree.children, config.vdev_tree.num_children),
        vdevs(config.spares, config.num_spares),
        vdevs(config.l2cache, config.num_l2cache),
    )


def _give_device(out: abi.rlibzfs_new_device, device: str | NewDevice) -> None:
    given = NewDevice(path=device) if isinstance(device, str) else device
    out.path = to_c(given.path)
    out.is_file = given.is_file


def _given_devices(devices: Iterable[str | NewDevice]) -> tuple[_Pointer[abi.rlibzfs_new_device], int]:
    given = list(devices)
    out = (abi.rlibzfs_new_device * len(given))()
    for new, device in zip(out, given):
        _give_device(new, device)
    return ctypes.cast(out, ctypes.POINTER(abi.rlibzfs_new_device)), len(given)


def _given_vdevs(vdevs: Iterable[str | NewDevice | NewVdev]) -> tuple[_Pointer[abi.rlibzfs_vdev_spec], int]:
    given = list(vdevs)
    out = (abi.rlibzfs_vdev_spec * len(given))()
    for spec, vdev in zip(out, given):
        if not isinstance(vdev, NewVdev):
            vdev = NewVdev(layout=VdevLayout.DEVICE, devices=[vdev])
        spec.layout = vdev.layout
        spec.devices, spec.num_devices = _given_devices(vdev.devices)
        spec.draid_data = unsigned(vdev.draid_data)
        spec.draid_spares = unsigned(vdev.draid_spares)
    return ctypes.cast(out, ctypes.POINTER(abi.rlibzfs_vdev_spec)), len(given)


def _give_vdevs(
    out: abi.rlibzfs_pool_vdevs,
    storage: Iterable[str | NewDevice | NewVdev],
    log: Iterable[str | NewDevice | NewVdev],
    special: Iterable[str | NewDevice | NewVdev],
    dedup: Iterable[str | NewDevice | NewVdev],
    cache: Iterable[str | NewDevice],
    spares: Iterable[str | NewDevice],
) -> None:
    out.storage, out.num_storage = _given_vdevs(storage)
    out.log, out.num_log = _given_vdevs(log)
    out.special, out.num_special = _given_vdevs(special)
    out.dedup, out.num_dedup = _given_vdevs(dedup)
    out.cache, out.num_cache = _given_devices(cache)
    out.spares, out.num_spares = _given_devices(spares)


def _want(
    args: abi.rlibzfs_pool_args | abi.rlibzfs_pools_args, props: Iterable[str], user_props: bool, io_stats: bool
) -> None:
    args.props, args.num_props = given_names(props)
    args.want = abi.RLIBZFS_POOL_CONFIG | abi.RLIBZFS_POOL_STATUS
    if user_props:
        args.want |= abi.RLIBZFS_POOL_USER_PROPS
    if io_stats:
        args.want |= abi.RLIBZFS_POOL_IO_STATS
    args.vdev_names.follow_links = True
    args.vdev_names.full_path = True


def _not_found(errnum: int, text: str, pool: str) -> ZfsError:
    error = ZfsError(errnum, text)
    error.area, error.subject = Area.IMPORT, pool
    return error


def check_pool_name(name: str) -> None:
    """Checks that a new pool could have the name, and raises `ZfsError` with the rule that it breaks."""
    if abi.load().rlibzfs_check_pool_name(to_c(name)):
        raise last_error()


class PoolCalls(Handle):
    """The calls on pools."""

    def pool(self, *, name: str, props: Iterable[str] = (), user_props: bool = False, io_stats: bool = False) -> Pool:
        """Reads an imported pool with its vdevs and its status, the properties that `props` names, and with
        `user_props` its user properties. `io_stats` also reads the queues and histograms of the I/O of each vdev. The
        vdevs have the names that `zpool status -LP` gives them.
        """
        args = abi.rlibzfs_pool_args()
        args.name = to_c(name)
        _want(args, props, user_props, io_stats)
        return self._taken(self._lib.rlibzfs_pool(self._zfs, args), _pool)

    def pools(self, *, props: Iterable[str] = (), user_props: bool = False, io_stats: bool = False) -> Listing[Pool]:
        """Lists the imported pools. It reads of each what `pool()` reads."""
        args = abi.rlibzfs_pools_args()
        _want(args, props, user_props, io_stats)
        listing = self._lib.rlibzfs_pools(self._zfs, args)
        return Listing(listing, self._lib.rlibzfs_pools_read, self._lib.rlibzfs_pools_close, _pool)

    def pool_exists(self, name: str) -> bool:
        """Whether an imported pool has the name, which one that is faulted or suspended has too."""
        exists = ctypes.c_bool()
        self._done(self._lib.rlibzfs_pool_exists(self._zfs, to_c(name), exists))
        return exists.value

    def create_pool(
        self,
        *,
        name: str,
        storage: Iterable[str | NewDevice | NewVdev],
        log: Iterable[str | NewDevice | NewVdev] = (),
        special: Iterable[str | NewDevice | NewVdev] = (),
        dedup: Iterable[str | NewDevice | NewVdev] = (),
        cache: Iterable[str | NewDevice] = (),
        spares: Iterable[str | NewDevice] = (),
        props: NewProps | None = None,
        features: Iterable[str] = (),
        disabled_features: Iterable[str] = (),
        root_props: NewProps | None = None,
        encryption: NewEncryption | None = None,
        force: bool = False,
        dry_run: bool = False,
        mount: bool = False,
    ) -> None:
        """Creates a pool and its root dataset, as `zpool create` does, and mounts nothing unless `mount` is set. A disk
        is used as it is, with no partition table written.

        `props` are the properties of the pool and `root_props` those of its root dataset, which `encryption` makes an
        encryption root. Every feature that the `compatibility` property allows is enabled but for `disabled_features`,
        and those in `features` are too.

        `force` skips the checks that the vdevs are alike, not too wide and redundant. `dry_run` checks all that can be
        checked without the kernel and creates nothing.
        """
        args = abi.rlibzfs_create_pool_args()
        args.name = to_c(name)
        _give_vdevs(args.vdevs, storage, log, special, dedup, cache, spares)
        args.props, args.num_props = given_props(props)
        args.features, args.num_features = given_names(features)
        args.disabled_features, args.num_disabled_features = given_names(disabled_features)
        args.root_props, args.num_root_props = given_props(root_props)
        args.encryption = given_encryption(encryption)
        args.force = force
        args.dry_run = dry_run
        args.mount = mount
        self._done(self._lib.rlibzfs_create_pool(self._zfs, args))

    def destroy_pool(self, *, name: str, unmount: bool = False) -> None:
        """Destroys a pool, as `zpool destroy` does.

        `unmount` unmounts everything in it first. Without it anything mounted fails the call with `Code.POOL_MOUNTED`,
        and `failures` has the mount points.
        """
        args = abi.rlibzfs_destroy_pool_args()
        args.name = to_c(name)
        args.unmount = unmount
        self._done(self._lib.rlibzfs_destroy_pool(self._zfs, args))

    def export_pool(self, *, name: str, unmount: bool = False, force: bool = False) -> None:
        """Exports a pool, as `zpool export` does, and unloads its keys. `force` exports a pool that uses a hot spare it
        shares with another pool.

        `unmount` unmounts everything in it first. Without it anything mounted fails the call with `Code.POOL_MOUNTED`,
        and `failures` has the mount points.
        """
        args = abi.rlibzfs_export_pool_args()
        args.name = to_c(name)
        args.unmount = unmount
        args.force = force
        self._done(self._lib.rlibzfs_export_pool(self._zfs, args))

    def _search[T](
        self,
        convert: Callable[[abi.rlibzfs_importable_pool], T],
        pool: str | int | None,
        paths: Iterable[str] | None,
        cache_file: str | None,
        destroyed: bool,
    ) -> Listing[T]:
        args = abi.rlibzfs_importable_pools_args()
        if paths is not None:
            args.paths, args.num_paths = given_names(paths)
        args.cache_file = optional_to_c(cache_file)
        if isinstance(pool, int):
            if not pool:
                raise ValueError("no pool has the GUID 0")  # C takes it for any pool.
            args.pool_guid = unsigned(pool)
        else:
            args.pool_name = optional_to_c(pool)
        args.destroyed = destroyed
        args.vdev_names.follow_links = True
        args.vdev_names.full_path = True
        listing = self._lib.rlibzfs_importable_pools(self._zfs, args)
        read, close = self._lib.rlibzfs_importable_pools_read, self._lib.rlibzfs_importable_pools_close
        return Listing(listing, read, close, convert)

    def importable_pools(
        self,
        *,
        pool: str | int | None = None,
        paths: Iterable[str] | None = None,
        cache_file: str | None = None,
        destroyed: bool = False,
    ) -> Listing[ImportablePool]:
        """Looks for the pools that could be imported, as `zpool import` does, and lists them. Reading a pool has the
        kernel try to load it, which writes nothing but can take seconds.

        `pool` is the name or the GUID of the one to look for. `paths` are the devices and files to look at, and the
        directories to look at each device and file of, and without them it looks at the block devices that `zpool
        import -s` looks at. `cache_file` is a cache file to find the pools in instead. `destroyed` finds destroyed
        pools too.
        """
        return self._search(_importable, pool, paths, cache_file, destroyed)

    def import_pool(
        self,
        *,
        pool: str | int,
        paths: Iterable[str] | None = None,
        cache_file: str | None = None,
        destroyed: bool = False,
        new_name: str | None = None,
        temporary: bool = False,
        props: NewProps | None = None,
        features: Iterable[str] = (),
        force: bool = False,
        allow_missing_log: bool = False,
    ) -> None:
        """Imports a pool, as `zpool import -N` does, which mounts nothing and loads no key.

        `pool` is its name or its GUID, which is found with one search rather than two. The search takes `paths`,
        `cache_file` and `destroyed` as `importable_pools()` does. It fails with `ENOENT` when there is no such pool,
        and with `ENOTUNIQ` when several have the name.

        `new_name` renames the pool, and with `temporary` only until it is exported. `props` are set and `features`
        enabled with the import. With `readonly` among them, `altroot` and `cachefile` are the only others.

        `force` imports a pool that another host had imported and did not export. Two hosts that have a pool imported at
        the same time destroy it. `allow_missing_log` imports a pool whose log devices are missing, without the last
        seconds of synchronous writes that they can hold.
        """
        args = abi.rlibzfs_import_pool_args()
        args.new_name = optional_to_c(new_name)
        args.temporary = temporary
        args.props, args.num_props = given_props(props)
        args.features, args.num_features = given_names(features)
        args.force = force
        args.allow_missing_log = allow_missing_log

        def import_found(found: abi.rlibzfs_importable_pool) -> bool:
            args.pool = ctypes.pointer(found)
            self._done(self._lib.rlibzfs_import_pool(self._zfs, args))
            return True

        paths = None if paths is None else list(paths)
        guid = pool if isinstance(pool, int) else None
        if guid is None:
            guids = {found.guid for found in self._search(_importable, pool, paths, cache_file, destroyed)}
            if len(guids) > 1:
                raise _not_found(errno.ENOTUNIQ, f"several pools that could be imported are called {pool}", str(pool))
            guid = next(iter(guids), None)
        if guid is None or not next(self._search(import_found, guid, paths, cache_file, destroyed), False):
            raise _not_found(errno.ENOENT, f"no pool that could be imported is called {pool}", str(pool))

    def set_pool_properties(self, *, pool: str, props: NewProps | None = None, features: Iterable[str] = ()) -> None:
        """Sets properties of a pool and enables features, as `zpool set` does, all of them or none. A `cachefile` that
        is given with others is set after them.
        """
        args = abi.rlibzfs_set_pool_properties_args()
        args.pool = to_c(pool)
        args.props, args.num_props = given_props(props)
        args.features, args.num_features = given_names(features)
        self._done(self._lib.rlibzfs_set_pool_properties(self._zfs, args))

    def supported_pool_features(self) -> tuple[PoolFeature, ...]:
        """The pool features that the loaded ZFS module supports."""
        features = self._lib.rlibzfs_supported_pool_features(self._zfs)
        return self._taken(features, lambda found: tuple(map(_feature, found.items[: found.count])))

    def upgrade_pool(self, *, pool: str, dry_run: bool = False) -> PoolUpgrade:
        """Enables every feature that the module supports and the `compatibility` property allows, as `zpool upgrade`
        does, and returns what changed. `dry_run` only works out what there is to upgrade.
        """
        args = abi.rlibzfs_upgrade_pool_args()
        args.pool = to_c(pool)
        args.dry_run = dry_run
        upgrade = ctypes.POINTER(abi.rlibzfs_pool_upgrade)()
        self._done(self._lib.rlibzfs_upgrade_pool(self._zfs, args, upgrade))
        return self._taken(
            upgrade, lambda found: PoolUpgrade(found.feature_flags, names(found.features, found.num_features))
        )

    def sync_pool(self, pool: str) -> None:
        """Waits until a pool has written out what it holds in memory, as `zpool sync` does."""
        self._done(self._lib.rlibzfs_sync_pool(self._zfs, to_c(pool)))

    def prefetch_pool(self, pool: str) -> None:
        """Reads the dedup table and the block reference table of a pool into the ARC, as `zpool prefetch` does."""
        self._done(self._lib.rlibzfs_prefetch_pool(self._zfs, to_c(pool)))

    def add_vdevs(
        self,
        *,
        pool: str,
        storage: Iterable[str | NewDevice | NewVdev] = (),
        log: Iterable[str | NewDevice | NewVdev] = (),
        special: Iterable[str | NewDevice | NewVdev] = (),
        dedup: Iterable[str | NewDevice | NewVdev] = (),
        cache: Iterable[str | NewDevice] = (),
        spares: Iterable[str | NewDevice] = (),
        force: bool = False,
        dry_run: bool = False,
    ) -> None:
        """Adds vdevs to a pool, as `zpool add` does. A RAID-Z or dRAID vdev cannot be removed again.

        `force` skips the checks that the storage vdevs are like those of the pool, not too wide and as redundant, and
        that the sector size is the pool's. `dry_run` checks the vdevs against the pool and adds nothing.
        """
        args = abi.rlibzfs_add_vdevs_args()
        args.pool = to_c(pool)
        _give_vdevs(args.vdevs, storage, log, special, dedup, cache, spares)
        args.force = force
        args.dry_run = dry_run
        self._done(self._lib.rlibzfs_add_vdevs(self._zfs, args))

    def attach_vdev(
        self, *, pool: str, device: str, new_device: str | NewDevice, rebuild: bool = False, force: bool = False
    ) -> None:
        """Attaches a device to `device`, as `zpool attach` does, which is a RAID-Z, a device on its own or one of a
        mirror. A device on its own becomes a mirror, and a mirror or RAID-Z grows by one device. Copying the data goes
        on after the call returns.

        `rebuild` copies the data of a mirror in the order of its blocks and checks it in a scrub afterwards. `force`
        attaches to a mirror that has 4 devices already, or to a RAID-Z that has 15.
        """
        args = abi.rlibzfs_attach_vdev_args()
        args.pool = to_c(pool)
        args.device = to_c(device)
        _give_device(args.new_device, new_device)
        args.rebuild = rebuild
        args.force = force
        self._done(self._lib.rlibzfs_attach_vdev(self._zfs, args))

    def replace_vdev(
        self, *, pool: str, device: str, new_device: str | NewDevice | None = None, rebuild: bool = False
    ) -> None:
        """Replaces a device, as `zpool replace` does, with `new_device` or with the disk or file that is now at its
        path. Copying the data goes on after the call returns, and the old device goes once it is done. `rebuild` copies
        it as `attach_vdev()` does.
        """
        args = abi.rlibzfs_replace_vdev_args()
        args.pool = to_c(pool)
        args.device = to_c(device)
        if new_device is not None:
            _give_device(args.new_device, new_device)
        args.rebuild = rebuild
        self._done(self._lib.rlibzfs_replace_vdev(self._zfs, args))

    def detach_vdev(self, *, pool: str, device: str) -> None:
        """Detaches a device from its mirror, or one that is being replaced or a hot spare in use from what holds it, as
        `zpool detach` does.
        """
        self._done(self._lib.rlibzfs_detach_vdev(self._zfs, to_c(pool), to_c(device)))

    def remove_vdev(self, *, pool: str, device: str) -> None:
        """Removes a top-level vdev, a cache device or a hot spare that is not in use, as `zpool remove` does. The data
        of a top-level vdev is copied to the others first, which goes on after the call returns.
        """
        self._done(self._lib.rlibzfs_remove_vdev(self._zfs, to_c(pool), to_c(device)))

    def cancel_vdev_removal(self, pool: str) -> None:
        """Stops the removal of a top-level vdev, which stays in the pool, as `zpool remove -s` does."""
        self._done(self._lib.rlibzfs_cancel_vdev_removal(self._zfs, to_c(pool)))

    def online_device(self, *, pool: str, device: str, expand: bool = False) -> int:
        """Brings a device online, as `zpool online` does, and returns the state that it is in then: a `VdevState`, or a
        number that only a newer ZFS module has. `expand` grows its top-level vdev to what the devices hold.
        """
        args = abi.rlibzfs_online_device_args()
        args.pool = to_c(pool)
        args.device = to_c(device)
        args.expand = expand
        state = ctypes.c_uint()
        self._done(self._lib.rlibzfs_online_device(self._zfs, args, state))
        return state.value

    def offline_device(self, *, pool: str, device: str, temporary: bool = False) -> None:
        """Takes a device offline, as `zpool offline` does, and with `temporary` only until the pool is next imported.
        It fails with `EBUSY` for one that the pool needs.
        """
        args = abi.rlibzfs_offline_device_args()
        args.pool = to_c(pool)
        args.device = to_c(device)
        args.temporary = temporary
        self._done(self._lib.rlibzfs_offline_device(self._zfs, args))

    def clear_pool_errors(self, *, pool: str, device: str | None = None) -> None:
        """Clears the error counts of a device or of the whole pool, as `zpool clear` does. It brings devices back
        online that faulted for errors, and resumes a suspended pool.
        """
        args = abi.rlibzfs_clear_pool_errors_args()
        args.pool = to_c(pool)
        args.device = optional_to_c(device)
        self._done(self._lib.rlibzfs_clear_pool_errors(self._zfs, args))

    def scan_pool(self, *, pool: str, scan: PoolScan) -> None:
        """Starts or stops a scrub or resilver, as `zpool scrub` and `zpool resilver` do. What it starts goes on after
        the call returns. When another scan or a rebuild is in the way, the code of the error says which, such as
        `Code.POOL_SCRUBBING` or `Code.POOL_RESILVERING`.
        """
        args = abi.rlibzfs_scan_pool_args()
        args.pool = to_c(pool)
        args.scan = scan
        self._done(self._lib.rlibzfs_scan_pool(self._zfs, args))

    def trim_pool(
        self, *, pool: str, trim: PoolTrim, devices: Iterable[str] = (), rate: int = 0, secure: bool = False
    ) -> None:
        """Starts, suspends or cancels the trims of the devices, or without any of the whole pool, as `zpool trim` does.
        A trim that it starts goes on after the call returns. When the error's `failures` lists devices, the others did
        as asked.

        `rate` is the most bytes to trim each second on each device, or 0 for no limit. `secure` has the devices erase
        what they trim, which few of them can.
        """
        args = abi.rlibzfs_trim_pool_args()
        args.pool = to_c(pool)
        args.devices, args.num_devices = given_names(devices)
        args.trim = trim
        args.rate = unsigned(rate)
        args.secure = secure
        self._done(self._lib.rlibzfs_trim_pool(self._zfs, args))

    def prune_dedup_table(self, *, pool: str, percentage: int = 0, older_than_days: int = 0) -> None:
        """Removes unique entries from the dedup table of a pool, as `zpool ddtprune` does: either a `percentage` of
        them, the oldest first, or those that are at least `older_than_days` old. Their blocks stay, but no new write is
        deduplicated against them.
        """
        args = abi.rlibzfs_prune_dedup_table_args()
        args.pool = to_c(pool)
        args.percentage = unsigned(percentage, 4)
        args.older_than_days = unsigned(older_than_days)
        self._done(self._lib.rlibzfs_prune_dedup_table(self._zfs, args))

    def wait_for_activity(self, *, pool: str, activity: WaitActivity, vdev_guid: int = 0) -> bool:
        """Waits until an activity has ended, as `zpool wait` does, and returns whether there was one to wait for. An
        export of the pool ends the wait too, but a signal does not. `vdev_guid` waits for the initializing or trimming
        of one vdev.
        """
        args = abi.rlibzfs_wait_for_activity_args()
        args.pool = to_c(pool)
        args.activity = activity
        args.vdev_guid = unsigned(vdev_guid)
        waited = ctypes.c_bool()
        self._done(self._lib.rlibzfs_wait_for_activity(self._zfs, args, waited))
        return waited.value
