#!/bin/sh
# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
#
# Usage: build.sh [OUT]. Builds nvoracle with libnvpair from the ZFS tree in
# ZFS_SRC into OUT, target/nvoracle by default, and prints OUT.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
zfs=${ZFS_SRC:?has to name a ZFS source tree}
exec "$here/../cbuild.sh" "${1:-$here/../../target/nvoracle}" -O1 -ltirpc \
    "$zfs/module/nvpair/nvpair.c" "$zfs/module/nvpair/fnvpair.c" \
    "$zfs/module/nvpair/nvpair_alloc_fixed.c" \
    "$zfs/lib/libnvpair/nvpair_alloc_system.c" "$zfs/lib/libspl/assert.c" \
    "$here/stubs.c" "$here/nvoracle.c"
