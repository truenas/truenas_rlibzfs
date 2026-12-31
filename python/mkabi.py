# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
"""Writes the modules of truenas_rlibzfs/abi, but for its __init__.py, from the C headers of libtruenas_rlibzfs.

usage: mkabi.py [DIRECTORY]

The comments of the headers become docstrings. Text whose comment says NULL can be None.
"""

from collections.abc import Iterable, Iterator
import os.path
from pathlib import Path
import re
import sys
import textwrap

HERE = Path(__file__).resolve().parent
INCLUDE = HERE.parent / "crates/truenas_rlibzfs_capi/include"
WIDTH = 120

# The ctypes type of each C type, and the Python type that it reads as.
SCALARS = {
    "bool": ("c_bool", "bool"),
    "double": ("c_double", "float"),
    "int": ("c_int", "int"),
    "int64_t": ("c_int64", "int"),
    "size_t": ("c_size_t", "int"),
    "uint32_t": ("c_uint32", "int"),
    "uint64_t": ("c_uint64", "int"),
}

ITEM = re.compile(
    r"""(?P<doc>(?:^//[^\n]*\n)*)^(?:
        \#define\ (?P<constant>\w+)\ (?P<value>\d+|UINT64_MAX)\n
        | enum\ (?P<enum>\w+)\ \{\n(?P<members>.*?)^\};\n
        | struct\ (?P<struct>\w+)(?:;|\ \{\n(?P<fields>.*?)^\};)\n
        | (?P<type>[a-z][\w\ *]*?)(?P<function>rlibzfs_\w+)\((?P<args>[^)]*)\);\n
    )""",
    re.VERBOSE | re.DOTALL | re.MULTILINE,
)
MEMBER = re.compile(r"(?P<doc>(?:^ +//[^\n]*\n)*)^ +(?P<name>\w+) = (?P<value>\d+),\n", re.MULTILINE)
FIELD = re.compile(
    r"(?P<doc>(?:^ +//[^\n]*\n)*)^ +(?P<type>[\w *]*?)(?P<name>\w+)(?:\[(?P<length>\d+)\])?;\n", re.MULTILINE
)
ARGUMENT = re.compile(r"\s*(?P<type>[\w *]*?)(?P<name>\w+)(?:,|$)")
# What a header has besides its items.
PREPROCESSOR = r"(?m)^(?:#|/\*|extern |\}).*\n|\n"

# Takes the place of a space at which no line may break.
TIE = "\0"


def matches(pattern: re.Pattern[str], text: str, besides: str = "") -> Iterator[re.Match[str]]:
    """The matches of a pattern in a text. It fails when the text has anything else, so that nothing goes missing."""
    if rest := re.sub(besides, "", pattern.sub("", text)):
        sys.exit(f"mkabi.py cannot read {rest!r}")
    return pattern.finditer(text)


def fill(text: str, indent: str = "", more: str = "    ") -> str:
    """Wraps a line, with `more` in front of each that follows the first."""
    lines = textwrap.wrap(text, WIDTH - len(indent + more), break_long_words=False, break_on_hyphens=False)
    return textwrap.indent(f"\n{more}".join(lines), indent).replace(TIE, " ")


def docstring(text: str, indent: str = "    ") -> str:
    line = f'{indent}"""{text}"""'
    return line if len(line) <= WIDTH else f'{fill(line.strip()[:-3], indent, "")}\n{indent}"""'


def ctype(decl: str, result: bool = False) -> str:
    """The ctypes type of a C type such as `const char *const *`."""
    base, stars = re.sub(r"\bconst\b|\*", "", decl).strip(), decl.count("*")
    if base == "void" and stars or base == "char" and result and not decl.startswith("const"):
        # Text that the program frees is one, since ctypes would copy a c_char_p into bytes and lose its address.
        base, stars = "c_void_p", stars - 1
    elif base == "char":
        base, stars = "c_char_p", stars - 1
    elif base.startswith("enum "):
        base = "c_uint"
    elif base.startswith("struct "):
        base = base.removeprefix("struct ")
    else:
        base = "None" if base == "void" else SCALARS[base][0]
    return "POINTER(" * stars + base + ")" * stars


def hint(kind: str, doc: str) -> str:
    """The Python type that a ctypes type reads as."""
    if kind == "c_char_p":
        return "bytes | None" if "NULL" in doc else "bytes"
    simple = {"c_void_p": "int | None", "c_uint": "int", **dict(SCALARS.values())}
    return simple.get(kind) or kind.replace("POINTER(", "_Pointer[").replace(")", "]")


def imports(source: str, names: Iterable[str]) -> str:
    """An import with constants in front of classes and both in front of the rest, as ruff sorts them."""
    order = sorted(names, key=lambda name: (not name.isupper(), name[0].islower(), name))
    return f"from {source} import {', '.join(order)}"


def module(about: str, exports: list[str], sections: list[list[str]], body: list[str]) -> str:
    """The text of a module, with a blank line between the sections of its imports."""
    head = [
        "# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS",
        "# SPDX-License-Identifier: MIT",
        "# Made by python/mkabi.py from the C headers. Do not edit it.",
        docstring(about, ""),
        "",
        "from __future__ import annotations",
        "",
    ]
    for section in filter(None, sections):
        head += [*section, ""]
    names = ", ".join(f'"{name}"' for name in exports)
    return "\n".join([*head, fill(f"__all__ = [{names}]"), *body, ""])


class Header:
    def __init__(self, name: str, about: str) -> None:
        self.name = name
        self.about = f"{about[0].upper()}{about[1:]}."
        text = (INCLUDE / f"truenas_rlibzfs/{name}.h").read_text()
        self.items = list(matches(ITEM, text, PREPROCESSOR))


class Headers:
    """All of the headers, with what their names are in Python and which header each is in."""

    def __init__(self) -> None:
        umbrella = (INCLUDE / "truenas_rlibzfs.h").read_text()
        parts = re.findall(r'^#include "truenas_rlibzfs/(\w+)\.h" +/\* (.*) \*/$', umbrella, re.MULTILINE)
        self.all = [Header(name, about) for name, about in parts]
        self.home: dict[str, str] = {}
        self.enums: dict[str, str] = {}
        self.members: dict[str, str] = {}
        for header in self.all:
            for item in header.items:
                if item["enum"]:
                    self.name_enum(header, item)
                elif item["struct"]:
                    self.home[item["struct"]] = header.name

    def name_enum(self, header: Header, item: re.Match[str]) -> None:
        name = "".join(word.title() for word in item["enum"].split("_")[1:])
        self.enums[item["enum"]] = name
        self.home[name] = header.name
        constants = [member["name"] for member in matches(MEMBER, item["members"])]
        start = len(os.path.commonprefix(constants).rpartition("_")[0]) + 1
        self.members |= {constant: f"{name}.{constant[start:]}" for constant in constants}

    def doc(self, item: re.Match[str]) -> str:
        """The comment of an item, with the members of enums as they are in Python."""
        text = " ".join(re.sub(r"(?m)^ *//", "", item["doc"]).split())
        return re.sub(r"\bRLIBZFS_\w+", lambda name: self.members.get(name[0], name[0]), text)

    def enum(self, item: re.Match[str]) -> list[str]:
        lines = ["", "", f"class {self.enums[item['enum']]}(IntEnum):", docstring(self.doc(item)), ""]
        for member in matches(MEMBER, item["members"]):
            name = self.members[member["name"]].partition(".")[2]
            lines += [f"    {name} = {member['value']}", docstring(self.doc(member))]
        return lines

    def struct(self, item: re.Match[str]) -> tuple[list[str], list[str]]:
        """The class of a struct, and its fields for ctypes, which come after all classes since they point to them."""
        lines = ["", "", f"class {item['struct']}(Structure):", docstring(self.doc(item))]
        if not item["fields"]:
            return lines, []
        lines.append("")
        layout = []
        for field in matches(FIELD, item["fields"]):
            name, doc = field["name"], self.doc(field)
            kind = ctype(field["type"])
            reads = hint(kind, doc)
            if field["length"]:
                kind, reads = f"{kind} * {field['length']}", f"Array[{kind}]"
            if field["type"].startswith("enum "):
                reads += f"  # {self.enums[field['type'].split()[1]]}"
            lines += [f"    {name}: {reads}", docstring(doc)]
            layout.append(f'("{name}",{TIE}{kind})')
        return lines, [fill(f"{item['struct']}._fields_ = [{', '.join(layout)}]")]

    def types(self, header: Header) -> str:
        """The module with the constants, the enums and the structs of a header."""
        exports: list[str] = []
        body: list[str] = []
        layouts = ["", ""]
        for item in header.items:
            if item["constant"]:
                exports.append(item["constant"])
                value = item["value"].replace("UINT64_MAX", "2**64 - 1")
                body += ["", f"{item['constant']} = {value}", docstring(self.doc(item), "")]
            elif item["enum"]:
                exports.append(self.enums[item["enum"]])
                body += self.enum(item)
            elif item["struct"]:
                exports.append(item["struct"])
                lines, layout = self.struct(item)
                body += lines
                layouts += layout
        code = re.sub(r'""".*?"""|  #[^\n]*', "", "\n".join(body + layouts), flags=re.DOTALL)
        standard = [imports("ctypes", set(re.findall(r"\b(?:Array|POINTER|Structure|c_\w+)\b", code)))]
        others, checking = [], []
        if "(IntEnum)" in code:
            standard.append("from enum import IntEnum")
        if "_Pointer[" in code:
            standard.append("from typing import TYPE_CHECKING")
            checking = ["if TYPE_CHECKING:", "    from ctypes import _Pointer"]
        for other in sorted({home for home in self.home.values() if home != header.name}):
            used = [name for name, home in self.home.items() if home == other and re.search(rf"\b{name}\b", code)]
            if used:
                others.append(imports(f".{other}", used))
        return module(header.about, exports, [standard, others, checking], body + layouts)

    def there(self, kind: str) -> str:
        """A type as another module names it, which is through the module of its header."""
        return re.sub(r"\w+", lambda name: f"{self.home[name[0]]}.{name[0]}" if name[0] in self.home else name[0], kind)

    def function(self, item: re.Match[str]) -> tuple[str, str]:
        """The method of a function, and its types for ctypes."""
        doc, result = self.doc(item), ctype(item["type"], True)
        names, kinds = ["self"], []
        for arg in matches(ARGUMENT, "" if item["args"] == "void" else item["args"]):
            kind = ctype(arg["type"])
            if kind == "c_uint":
                reads = f"{self.enums[arg['type'].split()[1]]}{TIE}|{TIE}int"
            elif kind == "c_void_p":
                reads = f"_Pointer[Any]{TIE}|{TIE}int{TIE}|{TIE}None"
            elif kind.startswith("POINTER("):
                reads = f"Ref[{kind[8:-1].replace('POINTER(', '_Pointer[').replace(')', ']')}]"
            else:
                reads = hint(kind, "")
            names.append(f"{arg['name']}:{TIE}{self.there(reads)}")
            kinds.append(self.there(kind))
        start, args = f"    def {item['function']}(", ", ".join([*names, "/"])
        end = f") -> {self.there(hint(result, doc))}:"
        if len(start + args + end) > WIDTH:
            args, end = f"\n{fill(args, '        ', '')}\n", f"    {end}"
        method = f"{start}{args}{end}".replace(TIE, " ") + f"\n{docstring(doc, '        ')}\n"
        return method, fill(f'"{item["function"]}": ({self.there(result)}, [{", ".join(kinds)}]),', "    ")

    def library(self) -> str:
        """The module with the functions of all headers."""
        functions = [self.function(item) for header in self.all for item in header.items if item["function"]]
        body = [
            "",
            "type Ref[T: _CData] = T | _Pointer[T] | None",
            '"""What a function takes for a pointer."""',
            "",
            "",
            "class Library(Protocol):",
            docstring(
                "The functions of libtruenas_rlibzfs. One that returns an address returns text that the program frees, "
                "which `ctypes.string_at()` reads."
            ),
            "",
            *(method for method, _ in functions),
            "",
            "CALLS: dict[str, tuple[Any, list[Any]]] = {",
            *(types for _, types in functions),
            "}",
            '"""The type of what each function returns, and those of its arguments."""',
        ]
        sections = [
            [
                imports("ctypes", set(re.findall(r"\b(?:POINTER|c_\w+)\b", "\n".join(body)))),
                "from typing import TYPE_CHECKING, Any, Protocol",
            ],
            [imports(".", (header.name for header in self.all))],
            ["if TYPE_CHECKING:", "    from ctypes import _CData, _Pointer"],
        ]
        return module("The functions.", ["CALLS", "Library", "Ref"], sections, body)


def main(directory: Path) -> None:
    headers = Headers()
    for header in headers.all:
        (directory / f"{header.name}.py").write_text(headers.types(header))
    (directory / "library.py").write_text(headers.library())


if __name__ == "__main__":
    main(Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "truenas_rlibzfs/abi")
