# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""The C interface of libtruenas_rlibzfs.

Everything has its name in C, but for the constants of an enum, which are the members of a class: `RLIBZFS_TYPE_VOLUME`
is `Type.VOLUME`. truenas_rlibzfs.h opens with the rules that all functions keep.
"""

import ctypes
from functools import cache
from typing import cast

from .base import *
from .error import *
from .events import *
from .key import *
from .library import CALLS, Library
from .pool import *
from .props import *
from .replication import *
from .resource import *
from .snapshot import *
from .vdev import *


@cache
def load() -> Library:
    """Loads the library. `ctypes.get_errno()` then returns the `errno` of a function that failed."""
    lib = ctypes.CDLL(f"libtruenas_rlibzfs.so.{RLIBZFS_ABI_VERSION}", use_errno=True)
    for name, (result, arguments) in CALLS.items():
        function = getattr(lib, name)
        function.restype, function.argtypes = result, arguments
    return cast(Library, lib)
