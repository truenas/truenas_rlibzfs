#!/bin/bash
# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
#
# Builds the pools that the live tests read, on files under /var/tmp, after
# destroying any earlier copy of them: POOL, with the datasets, and one pool
# POOL-<layout> for each vdev layout and pool state the pool tests compare. It
# creates and destroys pools, so run it as root in a throwaway VM, as
# tools/vm/vm.sh does. The pools mount beneath their own directory, which also
# keeps them out of the cache file that pools are imported from at boot.
#
#   fixture.sh POOL       builds the pools
#   fixture.sh -d POOL    only destroys them
set -euo pipefail

destroy_only=0
if [ "${1-}" = -d ]; then
	destroy_only=1
	shift
fi
pool=${1-}
if ! [[ $pool =~ ^[A-Za-z][A-Za-z0-9_.:-]*$ ]]; then
	echo "usage: $0 [-d] POOL, where POOL is a pool name" >&2
	exit 2
fi
files=/var/tmp/$pool

for name in $(zpool list -H -o name); do
	case $name in
	"$pool" | "$pool"-*) zpool destroy -f "$name" ;;
	esac
done
rm -rf "$files"
[ "$destroy_only" = 1 ] && exit 0

mkdir -p "$files"
truncate -s 256M "$files/d0" "$files/d1"
zpool create -f -R "$files/root" "$pool" mirror "$files/d0" "$files/d1"
zpool set user:note=hello "$pool"

zfs create -o user:sent=yes "$pool/fs"
zfs snapshot "$pool/fs@first"
zfs create "$pool/fs/child"
zfs snapshot "$pool/fs@second"
zfs clone "$pool/fs@first" "$pool/clone"
zfs create -V 16M "$pool/vol"
printf '%s' "$pool-passphrase" >"$files/key"
zfs create -o encryption=on -o keyformat=passphrase \
	-o keylocation="file://$files/key" "$pool/enc"
zfs send -p "$pool/fs@first" | zfs recv "$pool/recv"

# Every way a property gets its value and source.
zfs create -o compression=lz4 -o atime=off -o user:inherit=parent \
	-o mountpoint=/elsewhere "$pool/props"
zfs create -o user:inherit=child -o quota=64M -o refreservation=1M \
	-o filesystem_limit=5 -o snapshot_limit=7 -o recordsize=16K "$pool/props/a"
zfs create -o canmount=noauto "$pool/props/a/b"
zfs create -o mountpoint=legacy -o readonly=on "$pool/props/legacy"
zfs create -o casesensitivity=insensitive -o normalization=formD \
	-o utf8only=on -o copies=2 -o xattr=dir -o acltype=posix "$pool/props/zpl"
zfs create -o "user:spaced=a value with spaces" "$pool/props/with space"
zfs snapshot -r "$pool/props@snap"
zfs set compression=zstd-3 "$pool/props/a"
zfs create -V 8M -o volmode=dev -o compression=gzip-6 "$pool/props/vol"
zfs snapshot "$pool/props/vol@s1"
zfs send -p "$pool/props/a@snap" | zfs recv -o compression=off "$pool/recv2"

# Snapshots that each change what the dataset holds, bookmarks of them, and two
# holds on one of them.
zfs create -o compression=off "$pool/space"
mnt=$files/root/$pool/space
dd if=/dev/urandom of="$mnt/a" bs=128K count=8 status=none
zfs snapshot "$pool/space@s1"
dd if=/dev/urandom of="$mnt/b" bs=128K count=4 status=none
rm "$mnt/a"
zfs snapshot "$pool/space@s2"
dd if=/dev/urandom of="$mnt/c" bs=128K count=2 status=none
zfs snapshot "$pool/space@s3"
dd if=/dev/urandom of="$mnt/d" bs=128K count=1 status=none
zfs bookmark "$pool/space@s1" "$pool/space#b1"
zfs bookmark "$pool/space#b1" "$pool/space#copy"
zfs bookmark "$pool/space@s3" "$pool/space#b3"
zfs hold keep "$pool/space@s2"
zfs hold "another tag" "$pool/space@s2"

# Snapshots made in an order that neither their names nor the order the kernel
# lists them in follow.
zfs create "$pool/order"
for name in k c x a q f m z b t h o; do
	zfs snapshot "$pool/order@$name"
done

# A redaction bookmark, from a clone that removes a file.
zfs create "$pool/redact"
dd if=/dev/urandom of="$files/root/$pool/redact/a" bs=128K count=2 status=none
dd if=/dev/urandom of="$files/root/$pool/redact/b" bs=128K count=2 status=none
zfs snapshot "$pool/redact@base"
zfs clone "$pool/redact@base" "$pool/redact-clone"
rm "$files/root/$pool/redact-clone/b"
zfs snapshot "$pool/redact-clone@r"
zfs redact "$pool/redact@base" red "$pool/redact-clone@r"

# Enough user properties that their list outgrows the first output buffer.
value=$(head -c 100 /dev/zero | tr '\0' v)
props=()
for i in $(seq 1 2000); do
	props+=(-o "user:p$i=$value")
done
zfs create "${props[@]}" "$pool/many"

# The longest names. A dataset's and a snapshot's fill the 256 bytes of a name
# with their NUL (ZFS_MAX_DATASET_NAME_LEN), as the origin of a clone of the
# snapshot does in the clone's statistics, and a user property's name fills the
# 256 bytes of a ZAP name (ZAP_MAXNAMELEN).
fill() { head -c "$1" /dev/zero | tr '\0' "$2"; }
zfs create "$pool/names"
zfs create "$pool/names/$(fill $((255 - ${#pool} - 7)) l)"
snapped=$pool/names/$(fill $((253 - ${#pool} - 7)) s)
zfs create "$snapped"
zfs snapshot "$snapped@x"
zfs clone "$snapped@x" "$pool/names/clone"
zfs set "user:$(fill 250 u)=a long name" "$pool/names"

zpool scrub -w "$pool"

# Creates COUNT sparse files in $files/LAYOUT and prints their paths.
disks() {
	mkdir -p "$files/$1"
	for i in $(seq 0 $(($2 - 1))); do
		truncate -s 256M "$files/$1/d$i"
		printf '%s\n' "$files/$1/d$i"
	done
}

# Creates the pool POOL-LAYOUT: create LAYOUT [zpool create options] -- vdevs.
create() {
	local name=$pool-$1 opts=()
	shift
	while [ "$1" != -- ]; do
		opts+=("$1")
		shift
	done
	shift
	zpool create -f -R "$files/root" "${opts[@]}" "$name" "$@"
}

mapfile -t d < <(disks classes 9)
create classes -- mirror "${d[0]}" "${d[1]}" log mirror "${d[2]}" "${d[3]}" \
	special mirror "${d[4]}" "${d[5]}" dedup "${d[6]}" cache "${d[7]}" spare "${d[8]}"
zpool set comment=first "$pool-classes" "${d[0]}"
zpool set user:where=rack1 "$pool-classes" "${d[0]}"
zpool set user:role=fast "$pool-classes" mirror-0
zpool set checksum_n=7 "$pool-classes" "${d[0]}"
zpool set io_n=3 "$pool-classes" "${d[1]}"
zpool set failfast=off "$pool-classes" mirror-0

mapfile -t d < <(disks raidz 4)
create raidz -- raidz2 "${d[@]}"

mapfile -t d < <(disks draid 5)
create draid -- draid1:2d:1s "${d[@]}"

mapfile -t d < <(disks offline 2)
create offline -- mirror "${d[@]}"
zpool offline "$pool-offline" "${d[1]}"

mapfile -t d < <(disks faulted 2)
create faulted -- mirror "${d[@]}"
zpool offline -f "$pool-faulted" "${d[1]}"

mapfile -t d < <(disks missing 2)
create missing -- mirror "${d[@]}"
zpool export "$pool-missing"
rm "${d[1]}"
zpool import -d "$files/missing" -R "$files/root" "$pool-missing"

mapfile -t d < <(disks spare 3)
create spare -- mirror "${d[0]}" "${d[1]}" spare "${d[2]}"
zpool replace -w "$pool-spare" "${d[0]}" "${d[2]}"

mapfile -t d < <(disks legacy 1)
create legacy -d -- "${d[@]}"

mapfile -t d < <(disks v28 1)
create v28 -o version=28 -- "${d[@]}"

mapfile -t d < <(disks compat 1)
create compat -o compatibility=openzfs-2.0-linux -- "${d[@]}"

# A compatibility file that names an unknown feature once the pool exists.
mapfile -t d < <(disks badcompat 1)
printf 'async_destroy\n' >"$files/badcompat/features"
create badcompat -o compatibility="$files/badcompat/features" -- "${d[@]}"
printf 'no_such_feature\n' >>"$files/badcompat/features"

mapfile -t d < <(disks checkpoint 1)
create checkpoint -- "${d[@]}"
zpool checkpoint "$pool-checkpoint"

mapfile -t d < <(disks removed 2)
create removed -- "${d[@]}"
dd if=/dev/urandom of="$files/root/$pool-removed/data" bs=1M count=8 status=none
zpool sync "$pool-removed"
zpool remove -w "$pool-removed" "${d[1]}"

# A sequential rebuild starts a scrub in the transaction group it ends in.
mapfile -t d < <(disks rebuild 3)
create rebuild -- mirror "${d[0]}" "${d[1]}"
zpool attach -sw "$pool-rebuild" "${d[0]}" "${d[2]}"
zpool wait -t scrub "$pool-rebuild"

mapfile -t d < <(disks expand 4)
create expand -- raidz1 "${d[0]}" "${d[1]}" "${d[2]}"
zpool attach -w "$pool-expand" raidz1-0 "${d[3]}"
# The pool grows in an asynchronous task that a later txg starts and that logs
# the growth (spa_async_thread, module/zfs/spa.c). The fixture waits for it, so
# that tests do not see the pool change.
expanded() { grep -q 'vdev online' <<<"$(zpool history -i "$pool-expand")"; }
for _ in $(seq 100); do
	expanded && break
	zpool sync "$pool-expand"
	sleep 0.1
done
expanded

# Checksum errors on every read of a file leave entries in the error log: for a
# file of a mounted filesystem, of one unmounted later, and of a file removed
# later, whose entry stays for the snapshot that keeps it. Injecting remounts the
# file's filesystem, so the child goes first.
mapfile -t d < <(disks errors 1)
create errors -- "${d[@]}"
zfs create "$pool-errors/child"
mnt=$files/root/$pool-errors
for f in "$mnt/child/data" "$mnt/data" "$mnt/gone"; do
	dd if=/dev/urandom of="$f" bs=128K count=8 status=none
done
zpool sync "$pool-errors"
corrupt() {
	local handler
	handler=$(zinject -t data -e checksum -f 100 -am "$1" |
		sed -n 's/^Added handler \([0-9]*\).*/\1/p')
	cat "$1" >/dev/null 2>&1 || true
	zinject -c "$handler" >/dev/null
}
corrupt "$mnt/child/data"
zfs unmount "$pool-errors/child"
corrupt "$mnt/data"
corrupt "$mnt/gone"
zfs snapshot "$pool-errors@keep"
rm "$mnt/gone"

# Records larger than the first buffer a read of the history uses: channel
# programs, which the history logs whole. Their 1.5 MB outgrow the 1 MB ring that
# the 1 GB pool keeps after its creation records (spa_history_create_obj), and so
# the oldest of them is overwritten. A program whose output is over 1 MiB is
# logged with the output's size (zfsdev_ioctl_common, module/zfs/zfs_ioctl.c).
mapfile -t d < <(disks history 1)
truncate -s 1G "${d[0]}"
create history -- "${d[@]}"
for i in 1 2 3 4 5; do
	{
		printf -- '-- program %s\n-- ' "$i"
		head -c 300000 /dev/zero | tr '\0' x
		printf '\nreturn 0\n'
	} >"$files/history/big.lua"
	zfs program "$pool-history" "$files/history/big.lua" >/dev/null
done
echo 'return string.rep("x", 1100000)' >"$files/history/large.lua"
zfs program "$pool-history" "$files/history/large.lua" >/dev/null

# A pool for the event tests to change.
mapfile -t d < <(disks events 1)
create events -- "${d[@]}"

# Pools that another host still has imported, as copies of their devices show
# them that were made while this host had them under that host's id. The pool
# with multihost on has a second copy made some seconds later, as the host goes
# on writing to it. Its short time until a host without writes gives the pool up
# keeps the time short that an import waits for such writes
# (spa_activity_check_duration, module/zfs/spa.c).
hostid=/sys/module/spl/parameters/spl_hostid
failures=/sys/module/zfs/parameters/zfs_multihost_fail_intervals
kept=("$(cat "$hostid")" "$(cat "$failures")")
restore() {
	echo "${kept[0]}" >"$hostid"
	echo "${kept[1]}" >"$failures"
}
trap restore EXIT
mapfile -t d < <(disks others 2)
mkdir -p "$files/foreign" "$files/multihost"
echo 0x12345678 >"$hostid"
create foreign -- "${d[0]}"
create multihost -o multihost=on -- "${d[1]}"
echo "${kept[0]}" >"$hostid"
zpool sync "$pool-foreign"
cp --sparse=always "${d[0]}" "$files/foreign/d0"
echo 3 >"$failures"
zpool sync "$pool-multihost"
sleep 2
cp --sparse=always "${d[1]}" "$files/multihost/d0"
sleep 3
cp --sparse=always "${d[1]}" "$files/multihost/later"
zpool destroy "$pool-foreign"
zpool destroy "$pool-multihost"
rm -r "$files/others"
