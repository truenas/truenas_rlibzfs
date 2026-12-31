# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The kernel's events, which every pool shares, so that a test looks only at those of its own pool."""

from collections.abc import Iterator
import signal
import threading
import time

from helpers import Pools
import pytest

from truenas_rlibzfs import Event, VdevState, Zfs


def creations(events: Iterator[Event], pool: str) -> Iterator[str | None]:
    """The resources that events say were created in a pool."""
    for event in events:
        if event.history is not None and event.history.internal_name == "create" and event.pool == pool:
            yield event.history.resource


def test_events_of_a_pool(zfs: Zfs, pools: Pools) -> None:
    name = pools.create("mirror:2")
    zfs.create_resource(name=f"{name}/fs")
    pool = zfs.pool(name=name)
    disk, _ = pool.vdevs[0].children
    assert disk.path is not None
    zfs.offline_device(pool=name, device=disk.path)

    events = [event for event in zfs.events() if event.pool_guid == pool.guid]
    assert {event.pool for event in events} == {name}
    assert sorted(event.eid for event in events) == [event.eid for event in events]
    assert all(time.time() - 600 < event.time_sec <= time.time() for event in events)
    assert f"{name}/fs" in creations(iter(events), name)
    [offline] = [event for event in events if event.event_class == "resource.fs.zfs.statechange"]
    assert (offline.vdev_guid, offline.vdev_path) == (disk.guid, disk.path)
    assert (offline.vdev_state, offline.history) == (VdevState.OFFLINE, None)


def test_event_that_a_program_waits_for(zfs: Zfs, pools: Pools) -> None:
    name = pools.create()
    zfs.create_resource(name=f"{name}/before")
    events = zfs.events(blocking=True, skip_existing=True)
    ticks: list[int] = []

    def tick(number: int, _: object) -> None:
        ticks.append(number)
        assert len(ticks) < 600, "no event came for a minute"

    handler = signal.signal(signal.SIGALRM, tick)
    later = threading.Timer(1, zfs.create_resource, kwargs={"name": f"{name}/after"})
    later.start()
    try:
        signal.setitimer(signal.ITIMER_REAL, 0.1, 0.1)
        assert next(creations(events, name)) == f"{name}/after"
        assert ticks
        signal.signal(signal.SIGALRM, signal.default_int_handler)
        with pytest.raises(KeyboardInterrupt):
            next(creations(events, name))
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        signal.signal(signal.SIGALRM, handler)
        later.join()
