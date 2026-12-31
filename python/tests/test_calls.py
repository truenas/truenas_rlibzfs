# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""What the calls give the C library and what they make of its answers, without the ZFS module."""

from collections.abc import Callable, Iterator, Sequence
import ctypes
import dataclasses
import errno
import inspect
from typing import Any, NamedTuple, cast

import pytest

import truenas_rlibzfs
from truenas_rlibzfs import (
    AllSnapshots,
    CheckpointStats,
    Code,
    InheritSource,
    KeyFormat,
    MountOptions,
    MountXattr,
    NewDevice,
    NewEncryption,
    NewVdev,
    PoolScan,
    PoolTrim,
    RaidzExpandStats,
    RemovalStats,
    ReplicationCancel,
    ResumeStream,
    ScanStats,
    SendProgress,
    SendStream,
    SnapshotOrder,
    SnapshotTree,
    Type,
    UserQuota,
    UserQuotaType,
    VdevLayout,
    VdevStats,
    WaitActivity,
    Zfs,
    ZfsError,
    abi,
)
from truenas_rlibzfs._call import error
from truenas_rlibzfs._events import _event, _record
from truenas_rlibzfs._pool import _feature, _importable, _pool
from truenas_rlibzfs._replication import _status, _summary
from truenas_rlibzfs._resource import _resource

# Values for the parameters of each type. One that has to be given gets the first.
VALUES: dict[str, Sequence[Any]] = {
    "bool": [False, True],
    "int": [1, 2],
    "str": ["a", "b"],
    "str | int": [1, "a"],
    "bytes | bytearray": [b"key"],
    "Iterable[str]": [["a"]],
    "Sequence[str]": [["a"]],
    "Mapping[str, str]": [{"a:b": "c"}],
    "NewProps": [{"a": "b"}, {"a": 1}],
    "SendProgress": [SendProgress()],
    "ReplicationCancel": [ReplicationCancel()],
}


def arguments(call: Callable[..., object]) -> Iterator[dict[str, Any]]:
    """The least that a call can be given, and then that with each other value of each parameter."""
    parameters = [parameter for name, parameter in inspect.signature(call).parameters.items() if name != "self"]
    values = {parameter.name: VALUES[parameter.annotation.removesuffix(" | None")] for parameter in parameters}
    least = {
        parameter.name: values[parameter.name][0] for parameter in parameters if parameter.default is parameter.empty
    }
    yield least
    for parameter in parameters:
        before = least.get(parameter.name, parameter.default)
        yield from (least | {parameter.name: value} for value in values[parameter.name] if value != before)


def every[T](kind: Callable[..., T]) -> list[T]:
    return [kind(**given) for given in arguments(kind)]


for enum in (
    InheritSource,
    KeyFormat,
    MountXattr,
    PoolScan,
    PoolTrim,
    SnapshotOrder,
    Type,
    UserQuotaType,
    VdevLayout,
    WaitActivity,
):
    VALUES[enum.__name__] = list(enum)
for kind in (AllSnapshots, MountOptions, NewDevice, NewEncryption, ResumeStream, SendStream, SnapshotTree, UserQuota):
    VALUES[kind.__name__] = every(kind)
VALUES["str | NewDevice"] = every(NewDevice)
VALUES["Iterable[str | NewDevice]"] = VALUES["Sequence[str | NewDevice]"] = [[device] for device in every(NewDevice)]
VALUES["Iterable[str | NewDevice | NewVdev]"] = [[vdev] for vdev in every(NewVdev)]
VALUES["Iterable[UserQuota]"] = [[quota] for quota in every(UserQuota)]
VALUES["SendStream | ResumeStream"] = [*every(SendStream), *every(ResumeStream)]
VALUES["str | Iterable[str] | SnapshotTree"] = ["a", ["a", "b"], *every(SnapshotTree)]
VALUES["Snapshots"] = [*VALUES["str | Iterable[str] | SnapshotTree"], *every(AllSnapshots)]


def plain(value: Any) -> Any:
    """What C reads from an argument."""
    if isinstance(value, ctypes.Structure):
        fields = {field[0]: getattr(value, field[0]) for field in getattr(value, "_fields_", ())}
        return {
            name: [plain(item) for item in field[: fields[f"num_{name}"]]] if f"num_{name}" in fields else plain(field)
            for name, field in fields.items()
        }
    if isinstance(value, ctypes._Pointer):
        return plain(value.contents) if value else None
    return getattr(value, "value", value)


class Library:
    """Stands in for the C library. It keeps what it is given and fails, but for a search, which first finds a pool, an
    error log, which has an entry, and a listing of events until it is read or moved.
    """

    rlibzfs_last_error = abi.load().rlibzfs_last_error

    def __init__(self) -> None:
        self.given: list[tuple[str, list[Any]]] = []

    def __getattr__(self, name: str) -> Callable[..., int | None]:
        def call(*args: object) -> int | None:
            self.given.append((name, [plain(arg) for arg in args]))
            ctypes.set_errno(errno.EIO)
            return -1 if abi.library.CALLS[name][0] is ctypes.c_int else None

        return call

    def rlibzfs_importable_pools(self, _: object, args: object) -> Iterator[object]:
        self.given.append(("rlibzfs_importable_pools", [None, plain(args)]))
        return iter([ctypes.pointer(abi.rlibzfs_importable_pool(name=b"a", guid=1))])

    def rlibzfs_importable_pools_read(self, found: Iterator[object]) -> object:
        ctypes.set_errno(errno.EIO)
        return next(found, None)

    def rlibzfs_importable_pools_close(self, _: object) -> None:
        pass

    def rlibzfs_events(self, _: object) -> object:
        return "a listing"

    def rlibzfs_events_set_blocking(self, _: object, blocking: object) -> int:
        self.given.append(("rlibzfs_events_set_blocking", [None, blocking]))
        return 0

    def rlibzfs_events_close(self, _: object) -> None:
        pass

    def rlibzfs_error_log(self, _: object, pool: object) -> object:
        self.given.append(("rlibzfs_error_log", [None, pool]))
        return ctypes.pointer(abi.rlibzfs_error_entries(items=ctypes.pointer(abi.rlibzfs_error_entry()), count=1))


def given_to_c(name: str, arguments: dict[str, Any]) -> list[tuple[str, list[Any]]]:
    library, zfs = Library(), Zfs.__new__(Zfs)
    zfs._lib, zfs._zfs = cast(Any, library), cast(Any, None)
    with pytest.raises(ZfsError):
        list(getattr(zfs, name)(**arguments))
    return library.given


@pytest.mark.parametrize(
    "name", [name for name, _ in inspect.getmembers(Zfs, inspect.isfunction) if not name.startswith("_")]
)
def test_argument_or_failure_that_is_lost(name: str) -> None:
    seen: list[object] = []
    for given in arguments(getattr(Zfs, name)):
        found = given_to_c(name, given)
        assert found not in seen, given
        seen.append(found)


@pytest.mark.parametrize("call", [Zfs, SendProgress, ReplicationCancel])
def test_object_that_cannot_be_made(call: Callable[[], object], monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(abi, "load", Library)
    with pytest.raises(ZfsError):
        call()


@pytest.mark.parametrize("name", ["pool", "pools", "importable_pools"])
def test_device_whose_path_is_cut_or_a_link(name: str) -> None:
    [(_, (_, args))] = given_to_c(name, next(arguments(getattr(Zfs, name))))
    assert args["vdev_names"] == {"follow_links": True, "full_path": True}


def filled(kind: Any, name: str = "", leaf: bool = False) -> Any:
    """A value for C with something in each of its fields, which for text is the field's name and otherwise 1. Only a
    `leaf` has no vdevs beneath it.
    """
    if kind is ctypes.c_char_p:
        return name.encode()
    if issubclass(kind, ctypes._Pointer):
        value = filled(kind._type_, name, leaf)
        return ctypes.pointer(value if isinstance(value, ctypes.Structure) else kind._type_(value))
    if issubclass(kind, ctypes.Array):
        return kind(*[1] * kind._length_)
    if issubclass(kind, ctypes.Structure):
        fields = [field for field in getattr(kind, "_fields_", ()) if not (leaf and "children" in field[0])]
        return kind(**{field: filled(of, field, leaf or field == "children") for field, of in fields})
    return Code.CALL_ARGUMENT if name == "code" else 1


def lost(value: Any, name: str = "") -> Iterator[str]:
    """The fields of a result that have nothing in them, or the text of another field."""
    if isinstance(value, ZfsError) or hasattr(value, "_asdict"):
        for field, inner in (vars(value) if isinstance(value, ZfsError) else value._asdict()).items():
            if field != "children":
                yield from lost(inner, field)
    elif value and isinstance(value, (tuple, dict)):
        for inner in value.values() if isinstance(value, dict) else value:
            yield from lost(inner, name)
    elif not value or isinstance(value, str) and value != name:
        yield name


@pytest.mark.parametrize(
    ("convert", "kind"),
    [
        (error, abi.rlibzfs_error),
        (_event, abi.rlibzfs_event),
        (_feature, abi.rlibzfs_pool_feature),
        (_importable, abi.rlibzfs_importable_pool),
        (_pool, abi.rlibzfs_pool),
        (_record, abi.rlibzfs_history_record),
        (_resource, abi.rlibzfs_resource),
        (_status, abi.rlibzfs_send_status),
        (_summary, abi.rlibzfs_receive_summary),
    ],
)
def test_field_of_a_result_that_is_lost(convert: Callable[[Any], object], kind: type[ctypes.Structure]) -> None:
    assert list(lost(convert(filled(kind)))) == []


@pytest.mark.parametrize(
    ("result", "struct"),
    [
        (VdevStats, abi.rlibzfs_vdev_stats),
        (ScanStats, abi.rlibzfs_scan_stats),
        (RemovalStats, abi.rlibzfs_removal_stats),
        (CheckpointStats, abi.rlibzfs_checkpoint_stats),
        (RaidzExpandStats, abi.rlibzfs_raidz_expand_stats),
    ],
)
def test_statistic_that_is_missing(result: type[NamedTuple], struct: type[ctypes.Structure]) -> None:
    assert result._fields == tuple(field[0] for field in struct._fields_)


def calls() -> Iterator[tuple[str, Callable[..., object]]]:
    """Every call of the library, constructors of arguments included."""
    for name in truenas_rlibzfs.__all__:
        value = getattr(truenas_rlibzfs, name)
        if inspect.isfunction(value) or dataclasses.is_dataclass(value):
            yield name, cast(Callable[..., object], value)
    for owner in (Zfs, ReplicationCancel, SendProgress):
        yield owner.__name__, owner
        for name, method in inspect.getmembers(owner, inspect.isfunction):
            if not name.startswith("_"):
                yield f"{owner.__name__}.{name}", method


@pytest.mark.parametrize("call", [pytest.param(call, id=name) for name, call in calls()])
def test_arguments_that_are_not_given_by_keyword(call: Callable[..., object]) -> None:
    parameters = [parameter for name, parameter in inspect.signature(call).parameters.items() if name != "self"]
    if len(parameters) > 1:
        assert {parameter.kind for parameter in parameters} == {inspect.Parameter.KEYWORD_ONLY}
