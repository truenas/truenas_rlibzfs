#!/bin/sh
# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
#
# Usage: build.sh [OUT]. Builds proporacle from module/zcommon of the ZFS tree in
# ZFS_SRC into OUT, target/proporacle by default, and prints OUT. It dumps the
# property and feature tables, one entry per line, and with "names", the verdict
# of the name checks on each name read from stdin.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
zfs=${ZFS_SRC:?has to name a ZFS source tree}
exec "$here/../cbuild.sh" "${1:-$here/../../target/proporacle}" "-O1 -I$zfs/module/zcommon" "" \
    "$zfs/module/zcommon/zfs_prop.c" "$zfs/module/zcommon/zpool_prop.c" \
    "$zfs/module/zcommon/zprop_common.c" \
    "$zfs/module/zcommon/zfeature_common.c" \
    "$zfs/module/zcommon/zfs_namecheck.c" "$zfs/lib/libspl/assert.c" \
    "$here/../nvoracle/stubs.c" "$here/proporacle.c"
