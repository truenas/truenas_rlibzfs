#!/bin/bash
# SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
# SPDX-License-Identifier: MIT
#
# Runs tests as root in a QEMU VM that boots the TrueNAS kernel with the ZFS
# modules of a train's nightly release, for hosts without /dev/zfs.
#
#   vm.sh setup      build the VM disk with that kernel, ZFS and the train's
#                    truenas_pylibzfs installed
#   vm.sh start      boot a throwaway copy of the disk and load zfs
#   vm.sh test       build the tests of the ZFS crates and the C library here,
#                    then build the test pools there and run all of the tests,
#                    whose output is kept in tests.log beside the disk
#   vm.sh pytest [ARG...]
#                    do the same with the live tests of the Python library,
#                    which pytest runs with the arguments
#   vm.sh ssh CMD    run CMD in the VM as root
#   vm.sh stop       power the VM off
#
# TRAIN picks the train (master by default) and RLIBZFS_VM_DIR the directory
# that holds the images and what a VM writes. QEMU uses KVM when /dev/kvm is
# writable and emulates the CPU otherwise, which is many times slower.
set -euo pipefail

train=${TRAIN:-master}
dir=${RLIBZFS_VM_DIR:-/var/tmp/rlibzfs-vm}
port=${RLIBZFS_VM_SSH_PORT:-2222}
repo=$(cd "$(dirname "$0")/../.." && pwd)
key=$dir/id_ed25519
# A VM that does not answer for five minutes ends the call.
opts=(-i "$key" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=5
	-o BatchMode=yes -o ServerAliveInterval=30 -o ServerAliveCountMax=10)

vm_ssh() { ssh "${opts[@]}" -p "$port" root@127.0.0.1 "$@"; }
vm_scp() { scp "${opts[@]}" -P "$port" "$@"; }
download() { curl -fsSL --retry 5 --retry-all-errors "$@"; }

boot() {
	local accel=(-accel 'tcg,thread=multi' -cpu max)
	[ -w /dev/kvm ] && accel=(-accel kvm -cpu host)
	rm -f "$dir/qemu.pid"
	qemu-system-x86_64 -name rlibzfs -machine q35 "${accel[@]}" -smp 4 -m 4096 \
		-drive "file=$dir/disk.qcow2,if=virtio,format=qcow2" \
		-netdev "user,id=net0,hostfwd=tcp:127.0.0.1:$port-:22" -device virtio-net-pci,netdev=net0 \
		-display none -serial "file:$dir/console.log" -daemonize -pidfile "$dir/qemu.pid" "$@"
	for _ in $(seq 180); do
		vm_ssh true 2>/dev/null && return 0
		sleep 5
	done
	echo "the VM did not answer on port $port, see $dir/console.log" >&2
	return 1
}

halt() {
	[ -f "$dir/qemu.pid" ] || return 0
	local pid
	pid=$(cat "$dir/qemu.pid")
	vm_ssh poweroff 2>/dev/null || true
	for _ in $(seq 90); do
		if ! kill -0 "$pid" 2>/dev/null; then
			rm -f "$dir/qemu.pid"
			return 0
		fi
		sleep 2
	done
	kill "$pid"
	rm -f "$dir/qemu.pid"
}

fetch_once() {
	local url=$1 out=$2 deb glob
	shift 2
	rm -rf "$out"
	mkdir -p "$out"
	download -o "$out/manifest.json" "$url/manifest.json" || return
	download -o "$out/SHA256SUMS" "$url/SHA256SUMS" || return
	for deb in $(jq -r '.debs[]' "$out/manifest.json"); do
		for glob in "$@"; do
			# shellcheck disable=SC2254
			case $deb in
			$glob) download -o "$out/$deb" "$url/$deb" || return ;;
			esac
		done
	done
	(cd "$out" && sha256sum -c --quiet --ignore-missing SHA256SUMS)
}

# Starts over when it fails, because a new nightly release can replace the old one between two downloads.
fetch() {
	local repo=$1
	shift
	for _ in 1 2 3; do
		fetch_once "https://github.com/$repo/releases/download/$train-nightly" "$dir/debs/${repo#*/}" "$@" && return
		sleep 60
	done
	echo "the $train-nightly release of $repo cannot be fetched" >&2
	return 1
}

setup() {
	mkdir -p "$dir"
	[ -f "$key" ] || ssh-keygen -q -t ed25519 -N '' -f "$key"
	if [ ! -f "$dir/debian-13.qcow2" ]; then
		local images=https://cloud.debian.org/images/cloud/trixie/latest
		download -o "$dir/debian-13.qcow2.part" "$images/debian-13-generic-amd64.qcow2"
		download "$images/SHA512SUMS" |
			awk '$2 == "debian-13-generic-amd64.qcow2" { print $1 "  " d "/debian-13.qcow2.part" }' d="$dir" |
			sha512sum -c --quiet -
		mv "$dir/debian-13.qcow2.part" "$dir/debian-13.qcow2"
	fi
	rm -rf "$dir/debs"
	fetch truenas/linux 'linux-image-truenas-production-amd64_*'
	fetch truenas/zfs 'openzfs-libnvpair3_*' 'openzfs-libuutil3_*' 'openzfs-libzfs7_*' \
		'openzfs-libzfsbootenv1_*' 'openzfs-libzpool7_*' 'openzfs-zfs-modules-*' 'openzfs-zfsutils_*'
	fetch truenas/truenas_pyos 'python3-truenas-pyos_*'
	fetch truenas/truenas_pylibzfs 'python3-truenas-pylibzfs_*'
	local release built
	release=$(jq -r .release "$dir/debs/linux/manifest.json")
	built=$(jq -r .kernel_release "$dir/debs/zfs/manifest.json")
	if [ "$release" != "$built" ]; then
		echo "the $train-nightly ZFS modules are built for kernel $built, but the kernel release is $release" >&2
		exit 1
	fi
	rm -f "$dir/disk.qcow2" "$dir/kernel-release"
	qemu-img create -q -f qcow2 -F qcow2 -b "$dir/debian-13.qcow2" "$dir/disk.qcow2" 16G
	printf 'instance-id: rlibzfs\nlocal-hostname: rlibzfs\n' >"$dir/meta-data"
	printf '#cloud-config\ndisable_root: false\nssh_authorized_keys:\n  - %s\n' "$(cat "$key.pub")" >"$dir/user-data"
	cloud-localds "$dir/seed.img" "$dir/user-data" "$dir/meta-data"
	boot -drive "file=$dir/seed.img,if=virtio,format=raw"
	vm_ssh cloud-init status --wait >/dev/null || true
	vm_ssh mkdir -p /root/debs
	vm_scp "$dir"/debs/*/*.deb root@127.0.0.1:/root/debs/
	vm_ssh "export DEBIAN_FRONTEND=noninteractive
		echo 'Acquire::Retries \"5\";' >/etc/apt/apt.conf.d/80-retries &&
		apt-get update -q && apt-get install -y -q /root/debs/*.deb python3-pytest python3-pytest-xdist &&
		depmod -a '$release' &&
		rm -rf /root/debs && touch /etc/cloud/cloud-init.disabled"
	halt
	echo "$release" >"$dir/kernel-release"
}

start() {
	if [ ! -f "$dir/kernel-release" ]; then
		echo "run $0 setup first" >&2
		exit 1
	fi
	# QEMU keeps what the VM writes in TMPDIR, or else in /var/tmp.
	TMPDIR=$dir boot -snapshot
	local booted
	booted=$(vm_ssh uname -r)
	if [ "$booted" != "$(cat "$dir/kernel-release")" ]; then
		echo "the VM booted kernel $booted instead of $(cat "$dir/kernel-release")" >&2
		halt
		exit 1
	fi
	# TrueNAS always has a host id, which pools are stamped with and the hostid tests need.
	vm_ssh '[ -s /etc/hostid ] || zgenhostid'
	# shellcheck disable=SC2016
	vm_ssh 'modprobe zfs && echo "kernel $(uname -r), zfs $(cat /sys/module/zfs/version)"'
}

run_tests() {
	local bins ctest
	bins=$(cd "$repo" && cargo test -p truenas_zfs_ioctl -p truenas_rlibzfs -p truenas_rlibzfs_capi --release \
		--no-run --message-format=json |
		jq -r 'select(.profile.test == true and .executable != null) | .executable')
	ctest=$("$repo/tools/ctest/build.sh")
	vm_ssh 'rm -rf /var/tmp/rlibzfs-tests && mkdir -p /var/tmp/rlibzfs-tests/{bin,ctest}'
	# shellcheck disable=SC2086
	vm_scp $bins root@127.0.0.1:/var/tmp/rlibzfs-tests/bin/
	vm_scp "$ctest" "$(dirname "$ctest")"/libtruenas_rlibzfs.so.* root@127.0.0.1:/var/tmp/rlibzfs-tests/ctest/
	vm_scp "$repo/tools/fixture.sh" root@127.0.0.1:/var/tmp/rlibzfs-tests/
	vm_ssh 'chmod -R a+rX /var/tmp/rlibzfs-tests && bash /var/tmp/rlibzfs-tests/fixture.sh rlibzfs'
	# Each program runs as root and as nobody, since some reads are refused to other users, and one that fails keeps
	# none of the others from running.
	# shellcheck disable=SC2016
	vm_ssh 'cd /var/tmp/rlibzfs-tests || exit 1
	live="TRUENAS_RLIBZFS_REQUIRE_ZFS=1 TRUENAS_RLIBZFS_REQUIRE_SECRETMEM=1 TRUENAS_RLIBZFS_REQUIRE_PYLIBZFS=1"
	live="$live TRUENAS_RLIBZFS_TEST_POOL=rlibzfs"
	failed=
	for t in bin/*; do
		echo "== $t as root"
		env $live TRUENAS_RLIBZFS_REQUIRE_ROOT=1 "$t" || failed="$failed $t:root"
		echo "== $t as nobody"
		setpriv --reuid=nobody --regid=nogroup --clear-groups --reset-env \
			env PATH=/usr/sbin:/usr/bin $live TRUENAS_RLIBZFS_REQUIRE_UNPRIVILEGED=1 "$t" || failed="$failed $t:nobody"
	done
	ctest/ctest live || failed="$failed ctest"
	[ -z "$failed" ] || { echo "failed:$failed"; exit 1; }' 2>&1 | tee "$dir/tests.log"
}

run_pytest() {
	local ctest
	ctest=$("$repo/tools/ctest/build.sh")
	vm_ssh 'rm -rf /var/tmp/rlibzfs-pytest && mkdir /var/tmp/rlibzfs-pytest'
	vm_scp -r "$repo/python" "$repo/tools/fixture.sh" "$(dirname "$ctest")"/libtruenas_rlibzfs.so.* \
		root@127.0.0.1:/var/tmp/rlibzfs-pytest/
	vm_ssh "cd /var/tmp/rlibzfs-pytest && bash fixture.sh rlibzfs &&
		env LD_LIBRARY_PATH=/var/tmp/rlibzfs-pytest PYTHONPATH=python \
			TRUENAS_RLIBZFS_REQUIRE_ZFS=1 TRUENAS_RLIBZFS_TEST_POOL=rlibzfs \
			python3 -m pytest -n auto python/tests/live ${*@Q}" 2>&1 | tee "$dir/tests.log"
}

case ${1:-} in
setup) setup ;;
start) start ;;
test) run_tests ;;
pytest)
	shift
	run_pytest "$@"
	;;
ssh)
	shift
	vm_ssh "$@"
	;;
stop) halt ;;
*)
	sed -n '5,22p' "$0" | cut -c3-
	exit 2
	;;
esac
