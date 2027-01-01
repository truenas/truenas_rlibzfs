# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""What the calls of every area share."""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator, Mapping
import ctypes
import threading
from typing import TYPE_CHECKING, Any, NamedTuple
import weakref

from . import abi
from .abi import Area, Code, PropertySet, Source, Type, ValueType

if TYPE_CHECKING:
    from ctypes import _Pointer


class Failure(NamedTuple):
    """What failed, or stands in the way of the call."""

    name: str
    """The name of the resource, property, feature, device or host, or the mount point."""
    errnum: int
    """Why it failed, or 0 when the error's code says so."""
    kind: Type | None
    """The type of what a destroy left."""
    root_cause: bool
    """Whether a destroy left it for a reason of its own, rather than for another item of the list."""
    holds: tuple[str, ...]
    """The tags of the holds that kept a snapshot from being destroyed."""
    clones: tuple[str, ...]
    """The clones that kept a snapshot from being destroyed."""
    description: str | None
    """What a feature that the module lacks does."""


class ZfsError(OSError):
    """A call failed. `errno` and `strerror` tell why."""

    area: Area = Area.NONE
    """What the error is about."""
    code: Code = Code.NONE
    """The reason."""
    change_applied: bool = False
    """Whether the change that the call asks for was made, and only a later step failed."""
    subject: str | None = None
    """The pool, resource, property, device, file or argument that the error is about."""
    failures: tuple[Failure, ...] = ()
    """Each item that failed or stands in the way."""


class Prop(NamedTuple):
    """The value of a property, in the field that its type names."""

    value_type: ValueType
    """How the value is typed."""
    number: int | None
    """The value of a number property, or the number of an index property's value. A ratio is in hundredths. It is None
    for a limit that is not set.
    """
    text: str | None
    """The value of a string property, or the name of an index property's value."""
    names: tuple[str, ...]
    """The names of a value that is a list of them, such as `clones`."""
    guids: tuple[int, ...]
    """The GUIDs of a value that is a list of them, such as `redact_snaps`."""
    source: Source
    """Where the value comes from."""
    source_name: str | None
    """The resource that the property is inherited from."""


type NewProps = Mapping[str, str | int]
"""Values to set, by the names of the properties. The name of a user property holds a colon.

A number property takes a number, which for a size is in bytes, or `none` where there is no limit. A property such as
`compression` takes the name of one of its values, and any other takes text.
"""


# A listing looks these up for each of its items, which is much faster than a call of the enum.
TYPES = {member.value: member for member in Type}
VALUE_TYPES = {member.value: member for member in ValueType}
SOURCES = {member.value: member for member in Source}


def to_c(text: str) -> bytes:
    """Text for C, which would take what comes before a NUL for the whole text."""
    if "\0" in text:
        raise ValueError("embedded null character")
    return text.encode("utf-8", "surrogateescape")


def optional_to_c(text: str | None) -> bytes | None:
    return None if text is None else to_c(text)


def from_c(text: bytes) -> str:
    return text.decode("utf-8", "surrogateescape")


def unsigned(number: int, size: int = 8) -> int:
    """A number for a field of `size` bytes. ctypes would cut one that does not fit, and turn -1 into the largest."""
    number.to_bytes(size)
    return number


def optional(text: bytes | None) -> str | None:
    return None if text is None else from_c(text)


def number(number: int) -> int | None:
    return None if number == abi.RLIBZFS_NONE else number


def names(names: _Pointer[ctypes.c_char_p], count: int) -> tuple[str, ...]:
    return tuple(map(from_c, names[:count]))


def fields(struct: ctypes.Structure, names: Iterable[str]) -> list[Any]:
    """The fields of a struct that have the names."""
    return [getattr(struct, name) for name in names]


def error(error: abi.rlibzfs_error) -> ZfsError:
    out = ZfsError(error.errnum, from_c(error.text))
    out.area, out.code, out.change_applied = Area(error.area), Code(error.code), error.change_applied
    out.subject = optional(error.subject)
    out.failures = tuple(
        Failure(
            from_c(item.name),
            item.errnum,
            TYPES.get(item.kind),
            item.root_cause,
            names(item.holds, item.num_holds),
            names(item.clones, item.num_clones),
            optional(item.description),
        )
        for item in error.failures[: error.num_failures]
    )
    return out


def last_error() -> ZfsError:
    """The error of the calling thread's last call that failed."""
    return error(abi.load().rlibzfs_last_error().contents)


def prop(prop: abi.rlibzfs_prop) -> Prop:
    return Prop(
        VALUE_TYPES[prop.value_type],
        number(prop.number),
        optional(prop.text),
        names(prop.names, count) if (count := prop.num_names) else (),
        tuple(prop.guids[:count]) if (count := prop.num_guids) else (),
        SOURCES[prop.source],
        optional(prop.source_name) or None,
    )


def props(props: abi.rlibzfs_props) -> dict[str, Prop]:
    return {from_c(item.name): prop(item) for item in props.items[: props.count]}


def given_names(names: Iterable[str]) -> tuple[_Pointer[ctypes.c_char_p], int]:
    """Names as an array for C, and how many there are."""
    given = [to_c(name) for name in names]
    array = (ctypes.c_char_p * len(given))(*given)
    return ctypes.cast(array, ctypes.POINTER(ctypes.c_char_p)), len(given)


def given_props(values: NewProps | None) -> tuple[_Pointer[abi.rlibzfs_new_prop], int]:
    """Properties to set as an array for C, and how many there are."""
    props = (abi.rlibzfs_new_prop * len(values or ()))()
    for prop, (name, value) in zip(props, (values or {}).items()):
        prop.name = to_c(name)
        if isinstance(value, str):
            prop.text = to_c(value)
        else:
            prop.number = unsigned(value)
    return ctypes.cast(props, ctypes.POINTER(abi.rlibzfs_new_prop)), len(props)


def property_set_names(which: PropertySet) -> tuple[str, ...]:
    """The names of the properties in a set, which a read takes as its `props`."""
    count = ctypes.c_size_t()
    found = abi.load().rlibzfs_property_set_names(which, count)
    if not found:
        raise last_error()
    return names(found, count.value)


class Listing[T](Iterator[T]):
    """An iterator that reads each item when it is asked for.

    An item that cannot be read raises `ZfsError`. Asked again, the iterator goes on with the rest where it can, and
    ends otherwise.
    """

    def __init__[L, S: ctypes.Structure](
        self, listing: L, read: Callable[[L], _Pointer[S]], close: Callable[[L], None], convert: Callable[[S], T]
    ) -> None:
        if not listing:
            raise last_error()

        def item() -> T | None:
            if found := read(listing):
                return convert(found.contents)
            if ctypes.get_errno():
                raise last_error()
            return None

        self._item = item
        # ctypes lets other threads run during a call, and C takes a listing from one thread at a time.
        self._lock = threading.Lock()
        self._close = weakref.finalize(self, close, listing)
        self._close.atexit = False

    def __next__(self) -> T:
        with self._lock:
            if self._close.alive:
                item = self._item()
                if item is not None:
                    return item
                self._close()
        raise StopIteration


class Handle:
    """The opened module, with what the calls of every area need."""

    def __init__(self, *, history_prefix: str | None = None, no_history: bool = False) -> None:
        """A change logs a line to the pool's history, with `history_prefix` in front of it, or `truenas-rlibzfs: `.
        With `no_history` it logs nothing.
        """
        args = abi.rlibzfs_open_args()
        args.history_prefix = optional_to_c(history_prefix)
        args.no_history = no_history
        self._lib = abi.load()
        self._zfs = self._lib.rlibzfs_open(args)
        if not self._zfs:
            raise last_error()
        # A daemon thread can still be in a call when the program exits, which closes the handle anyway.
        weakref.finalize(self, self._lib.rlibzfs_close, self._zfs).atexit = False

    def _done(self, result: int) -> None:
        """Raises the error of a call that failed."""
        if result:
            raise last_error()

    def _taken[S: ctypes.Structure, T](self, result: _Pointer[S], convert: Callable[[S], T]) -> T:
        """What a call returned, converted and freed."""
        if not result:
            raise last_error()
        try:
            return convert(result.contents)
        finally:
            self._lib.rlibzfs_free(result)
