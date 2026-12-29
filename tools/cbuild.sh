#!/bin/sh
# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
#
# Usage: cbuild.sh OUT FLAGS LIBS SRC... Compiles each C source against the ZFS
# tree in ZFS_SRC with FLAGS added, links them with LIBS into OUT and prints
# OUT. The build scripts of nvoracle and proporacle run it.
set -eu

zfs=${ZFS_SRC:?has to name a ZFS source tree}
out=$1 flags=$2 libs=$3
shift 3
obj=$(mktemp -d)
trap 'rm -rf "$obj"' EXIT

cc=${CC:-cc}
cflags="$flags -g -D_GNU_SOURCE -D_REENTRANT -DNDEBUG -Wno-unused
    -I$zfs/include -I$zfs/lib/libspl/include -I$zfs/lib/libspl/include/os/linux
    -I/usr/include/tirpc
    -include $zfs/lib/libspl/include/sys/feature_tests.h
    -include $zfs/lib/libspl/include/os/linux/sys/sysmacros.h"

for src in "$@"; do
	# shellcheck disable=SC2086
	$cc $cflags -c "$src" -o "$obj/$(basename "$src" .c).o"
done
mkdir -p "$(dirname "$out")"
# shellcheck disable=SC2086
$cc "$obj"/*.o $libs -lpthread -o "$out"
echo "$out"
