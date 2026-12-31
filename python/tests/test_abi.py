# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Compares the ctypes declarations with the C headers."""

import ctypes
from pathlib import Path
import subprocess
import sys

from truenas_rlibzfs import abi

PYTHON = Path(__file__).resolve().parents[1]
INCLUDE = PYTHON.parent / "crates/truenas_rlibzfs_capi/include"


def test_declarations_of_other_headers(tmp_path: Path) -> None:
    subprocess.run([sys.executable, PYTHON / "mkabi.py", tmp_path], check=True)
    made = {module.name: module.read_text() for module in tmp_path.iterdir()}
    current = {module.name: module.read_text() for module in Path(abi.__file__).parent.glob("*.py")}
    stale = [name for name, text in made.items() if current.get(name) != text]
    assert stale == [], "run python3 python/mkabi.py"


def test_struct_laid_out_unlike_in_c() -> None:
    source = ["#include <stddef.h>", "#include <truenas_rlibzfs.h>"]
    for name, struct in vars(abi).items():
        if isinstance(struct, type) and issubclass(struct, ctypes.Structure) and hasattr(struct, "_fields_"):
            source.append(f'_Static_assert(sizeof(struct {name}) == {ctypes.sizeof(struct)}, "{name}");')
            for field, *_ in struct._fields_:
                at = f"offsetof(struct {name}, {field})"
                source.append(f'_Static_assert({at} == {getattr(struct, field).offset}, "{name}.{field}");')
    assert len(source) > 700
    command = ["cc", "-std=c11", "-fsyntax-only", "-I", str(INCLUDE), "-x", "c", "-"]
    subprocess.run(command, input="\n".join([*source, ""]), text=True, check=True)
