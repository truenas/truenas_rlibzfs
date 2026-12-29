#!/bin/sh
# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
#
# Usage: build.sh [OUT]. Builds libtruenas_rlibzfs and the C program that tests
# it into the directory OUT, target/ctest by default, and prints the program's
# path. It fails when a header does not compile as C or C++ on its own, when the
# library exports a function that the program does not call, or when its exports
# are not those that the headers declare and
# debian/libtruenas-rlibzfs1.symbols lists.
# shellcheck disable=SC2086
set -eu

here=$(cd "$(dirname "$0")" && pwd)
crate=$here/../../crates/truenas_rlibzfs_capi
include=$crate/include
out=${1:-$here/../../target/ctest}
mkdir -p "$out"
out=$(cd "$out" && pwd)

library=$(cd "$crate" && cargo build --release --lib --message-format=json |
    sed -n 's/.*"\([^"]*\/libtruenas_rlibzfs_capi\.so\)".*/\1/p' | tail -n 1)
soname=$(readelf -d "$library" | sed -n 's/.*(SONAME).*\[\(.*\)\]$/\1/p')
cp "$library" "$out/$soname"
ln -sf "$soname" "$out/libtruenas_rlibzfs.so"

flags="-Wall -Wextra -Wpedantic -Werror"
sed -n 's/^enum \(rlibzfs_[a-z0-9_]*\) {$/_Static_assert(sizeof(enum \1) == 4, "\1");/p' \
    "$include"/truenas_rlibzfs/*.h >"$out/enums.c"
[ -s "$out/enums.c" ]
${CC:-cc} -std=c11 $flags -fsyntax-only -I "$include" -include truenas_rlibzfs.h "$out/enums.c"
for header in "$include"/truenas_rlibzfs.h "$include"/truenas_rlibzfs/*.h; do
    printf '#include <%s>\n' "${header#"$include"/}" | tee "$out/header.c" >"$out/header.cpp"
    ${CC:-cc} -std=c11 $flags -fsyntax-only -I "$include" "$out/header.c"
    ${CXX:-c++} $flags -fsyntax-only -I "$include" "$out/header.cpp"
done

# The sanitizers are linked in, so that the program runs where they are not
# installed.
${CC:-cc} -std=c11 -D_GNU_SOURCE $flags -g -O1 -fsanitize=address,undefined -static-libasan -static-libubsan \
    -I "$include" -o "$out/ctest" "$here"/*.c -L "$out" -ltruenas_rlibzfs "-Wl,-rpath,\$ORIGIN"

nm -D --defined-only "$library" | sed -n 's/.* T \(.*\)/\1/p' | sort >"$out/exported"
nm -D --undefined-only "$out/ctest" | sed -n 's/.* U \(rlibzfs_[a-z0-9_]*\).*/\1/p' | sort >"$out/called"
if ! cmp -s "$out/exported" "$out/called"; then
    echo "exported, but not called by the test:" >&2
    comm -23 "$out/exported" "$out/called" >&2
    exit 1
fi
if ! sed -nE 's/^[a-z][^(]*[ *]([a-z0-9_]+)\(.*/\1/p' "$include"/truenas_rlibzfs/*.h | sort |
    diff - "$out/exported" >&2; then
    echo "the headers declare other functions (<) than the library exports (>)" >&2
    exit 1
fi
symbols=$here/../../debian/libtruenas-rlibzfs1.symbols
if ! sed -n 's/^ \(.*\)@Base .*/\1/p' "$symbols" | diff - "$out/exported" >&2; then
    echo "debian/libtruenas-rlibzfs1.symbols lists other functions (<) than the library exports (>)" >&2
    exit 1
fi
echo "$out/ctest"
