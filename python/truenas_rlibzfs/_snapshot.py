# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Snapshots and their holds."""

from __future__ import annotations

from collections.abc import Iterable, Mapping, Sequence
import ctypes
from dataclasses import dataclass

from . import abi
from ._call import Listing, from_c, given_names, given_props, names, optional_to_c, to_c, unsigned
from ._resource import Resource, ResourceCalls, want
from .abi import SnapshotOrder, SnapshotSelect


@dataclass(frozen=True, slots=True, kw_only=True)
class SnapshotTree:
    """The snapshots called `name` of a filesystem or volume and of everything beneath it."""

    resource: str
    """The filesystem or volume."""
    name: str
    """What follows the `@`."""
    exclude: Sequence[str] = ()
    """Filesystems and volumes to leave out with everything beneath them."""


@dataclass(frozen=True, slots=True, kw_only=True)
class AllSnapshots:
    """Every snapshot of a filesystem or volume."""

    resource: str
    """The filesystem or volume."""
    recursive: bool = False
    """Adds the snapshots of everything beneath it."""


type Snapshots = str | Iterable[str] | SnapshotTree | AllSnapshots
"""A snapshot, several in one pool, those of a name in a tree, or all."""


def _select(selection: abi.rlibzfs_snapshot_selection, snapshots: Snapshots) -> None:
    if isinstance(snapshots, SnapshotTree):
        selection.select = SnapshotSelect.TREE
        selection.resource = to_c(snapshots.resource)
        selection.name = to_c(snapshots.name)
        selection.exclude, selection.num_exclude = given_names(snapshots.exclude)
    elif isinstance(snapshots, AllSnapshots):
        selection.select = SnapshotSelect.ALL
        selection.resource = to_c(snapshots.resource)
        selection.recursive = snapshots.recursive
    else:
        given = [snapshots] if isinstance(snapshots, str) else snapshots
        selection.names, selection.num_names = given_names(given)


class SnapshotCalls(ResourceCalls):
    """The calls on snapshots."""

    def snapshots(
        self,
        *,
        resource: str,
        props: Iterable[str] = (),
        user_props: bool = False,
        mount_point: bool = False,
        encryption: bool = False,
        min_txg: int = 0,
        max_txg: int = 0,
        order: SnapshotOrder = SnapshotOrder.UNSORTED,
    ) -> Listing[Resource]:
        """Lists the snapshots of a filesystem or volume, in the kernel's order unless `order` is another. `min_txg` and
        `max_txg` are the first and the last transaction group whose snapshots it lists. It reads of each what
        `resource()` reads.
        """
        args = abi.rlibzfs_snapshots_args()
        args.resource = to_c(resource)
        want(args, props, user_props, mount_point, encryption)
        args.min_txg = unsigned(min_txg)
        args.max_txg = unsigned(max_txg)
        args.order = order
        return self._resources(self._lib.rlibzfs_snapshots(self._zfs, args))

    def create_snapshots(
        self, *, snapshots: str | Iterable[str] | SnapshotTree, user_props: Mapping[str, str] | None = None
    ) -> tuple[str, ...]:
        """Takes snapshots, all of them or none, in one transaction group, and returns their full names."""
        args = abi.rlibzfs_create_snapshots_args()
        _select(args.snapshots, snapshots)
        args.user_props, args.num_user_props = given_props(user_props)
        created = ctypes.POINTER(abi.rlibzfs_names)()
        self._done(self._lib.rlibzfs_create_snapshots(self._zfs, args, created))
        return self._taken(created, lambda found: names(found.items, found.count))

    def destroy_snapshots(
        self,
        *,
        snapshots: Snapshots,
        defer: bool = False,
        release_holds: bool = False,
        clones: bool = False,
        unmount: bool = False,
        independently: bool = False,
    ) -> None:
        """Destroys snapshots, all of them or none unless `independently` is set. One that does not exist is skipped.

        `release_holds` releases their holds first, and `clones` destroys their clones first. `defer` marks a snapshot
        that has holds or clones, which goes with the last of them.

        `unmount` unmounts the snapshots and clones first. Without it a mounted clone fails the whole call with
        `Code.RESOURCE_MOUNTED`, and `failures` has the mount points. A snapshot then fails with `EBUSY` while it is
        mounted anywhere but in `.zfs/snapshot`.
        """
        args = abi.rlibzfs_destroy_snapshots_args()
        _select(args.snapshots, snapshots)
        args.defer = defer
        args.release_holds = release_holds
        args.clones = clones
        args.unmount = unmount
        args.independently = independently
        self._done(self._lib.rlibzfs_destroy_snapshots(self._zfs, args))

    def rename_snapshot(self, *, snapshot: str, to: str, recursive: bool = False, no_unmount: bool = False) -> None:
        """Renames a snapshot to the full name `to`, as `zfs rename` does, and with `recursive` the snapshots of the
        same name beneath the filesystem or volume too. `no_unmount` leaves it mounted beneath `.zfs/snapshot`.
        """
        args = abi.rlibzfs_rename_snapshot_args()
        args.snapshot = to_c(snapshot)
        args.to = to_c(to)
        args.recursive = recursive
        args.no_unmount = no_unmount
        self._done(self._lib.rlibzfs_rename_snapshot(self._zfs, args))

    def rollback_resource(
        self,
        *,
        snapshot: str,
        destroy_newer: bool = False,
        destroy_clones: bool = False,
        unmount: bool = False,
    ) -> None:
        """Rolls a filesystem or volume back to a snapshot, as `zfs rollback` does. It fails with `EEXIST` when there
        are newer snapshots or bookmarks, unless `destroy_newer` destroys them. `destroy_clones` destroys their clones
        too. `unmount` unmounts what it destroys first, as for `destroy_snapshots()`.
        """
        args = abi.rlibzfs_rollback_resource_args()
        args.snapshot = to_c(snapshot)
        args.destroy_newer = destroy_newer
        args.destroy_clones = destroy_clones
        args.unmount = unmount
        self._done(self._lib.rlibzfs_rollback_resource(self._zfs, args))

    def snapshot_holds(self, snapshot: str) -> dict[str, int]:
        """The tags of a snapshot's holds, each with the time when it was placed, in seconds since the epoch."""
        holds = self._lib.rlibzfs_snapshot_holds(self._zfs, to_c(snapshot))
        return self._taken(holds, lambda found: {from_c(hold.tag): hold.time for hold in found.items[: found.count]})

    def hold_snapshots(self, *, snapshots: Snapshots, tag: str) -> tuple[str, ...]:
        """Holds snapshots, all of them or none, so that they cannot be destroyed until the holds are released. It skips
        those that do not exist and returns their names.
        """
        args = abi.rlibzfs_hold_snapshots_args()
        _select(args.snapshots, snapshots)
        args.tag = to_c(tag)
        skipped = ctypes.POINTER(abi.rlibzfs_names)()
        self._done(self._lib.rlibzfs_hold_snapshots(self._zfs, args, skipped))
        return self._taken(skipped, lambda found: names(found.items, found.count))

    def release_holds(self, *, snapshots: Snapshots, tag: str | None = None) -> None:
        """Releases the holds with a tag, or without one every hold, all of them or none. A snapshot whose destroy was
        deferred goes with its last hold.
        """
        args = abi.rlibzfs_release_holds_args()
        _select(args.snapshots, snapshots)
        args.tag = optional_to_c(tag)
        self._done(self._lib.rlibzfs_release_holds(self._zfs, args))
