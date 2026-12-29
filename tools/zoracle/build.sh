#!/bin/sh
# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
#
# Usage: build.sh [OUT]. Builds zoracle against the system's zlib and prints OUT. In deflate mode it reads
# requests of a level, a strategy and bytes and answers each with the zlib stream deflate() makes of them; in
# inflate mode, requests of a limit and bytes, answered with what uncompress() returns and makes of them. Each
# number is four bytes little-endian, and each run of bytes follows its length.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
out=${1:-$here/../../target/zoracle}
mkdir -p "$(dirname "$out")"
${CC:-cc} -O1 -g -Wall -o "$out" "$here/zoracle.c" -lz
echo "$out"
