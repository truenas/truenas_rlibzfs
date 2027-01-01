# truenas_rlibzfs

Access to ZFS pools and resources from Rust through the `/dev/zfs` ioctls,
without linking libzfs, libzfs_core or libnvpair.

The workspace has four crates under `crates/`.

- `truenas_nvpair` reads and writes name-value lists in the native layout
  that libnvpair and the ZFS kernel module use, and in XDR. It exists only as
  the layer between the typed structs and the ioctls, replication streams,
  labels and cache files, not as a general-purpose nvlist library.
- `truenas_zfs_ioctl` sends each ioctl as the kernel takes it and returns what
  the kernel returns, checking nothing the kernel does not. It targets the ZFS
  2.4 module of the TrueNAS trains on Linux 6.18 or later, and checks the
  kernel and module versions before it sends anything.
- `truenas_rlibzfs` builds the model that `zfs` and `zpool` show on top of
  it: defaults, inheritance, status explanations, checked setters and keys.
- `truenas_rlibzfs_capi` is `truenas_rlibzfs` for C programs: the shared
  library `libtruenas_rlibzfs` and its header, `truenas_rlibzfs.h`.

`python/` has a Python library that calls the C library.

`truenas_rlibzfs` reads:

- pools, with their configuration, vdev tree, statistics, properties and the
  status that `zpool status` reports and explains, and their vdevs named and
  grouped as `zpool status` names and groups them
- the queues and histograms of each vdev's I/O, which `zpool iostat` shows with
  `-q`, `-l`, `-w` and `-r`
- the pools that could be imported, found by the labels of the devices in
  `/dev`, at given paths or in a cache file, with the state and the explanation
  that `zpool import` prints for each
- the label of a device, which says what pool it is or was part of
- filesystems, volumes, snapshots and bookmarks, with their properties as
  `zfs get` derives them, through iterators over children, snapshots and whole
  trees
- holds, the space written since a snapshot or bookmark, and the space that
  destroying a range of snapshots would free
- a pool's history, its error log and the properties of its vdevs
- what each user, group and project uses of a filesystem or snapshot, and the
  limits on it, as `zfs userspace` reads them, or the figure of only one of them
- the kernel's event stream, from any point in it
- whether a filesystem, volume, snapshot or pool exists, from the fixed
  statistics the kernel returns without reading any property, and whether a
  name can be one's, as `truenas_pylibzfs`'s `name_is_valid` decides
- the root filesystem of each pool, as `truenas_pylibzfs`'s
  `iter_root_filesystems` lists them

A read takes the set of properties it wants, `ZfsPropSet` or
`PoolPropSet`, with the named sets of `truenas_pylibzfs`'s `property_sets`.
Ask for the narrowest set that holds what you read. `type`, `guid`,
`createtxg` and `origin` cost nothing beyond the lookup; any other resource
property makes the kernel build the whole property list of each resource, and
`ALL` adds an ioctl, the mount table and the pool's alternate root on top. The
properties that `zfs get all` and `zpool get all` hide are not offered. The
alternate roots are cached in the `Zfs` handle until a pool is created,
imported, exported or destroyed. The kernel does not mark a read-only import or
a `zpool export -F` by another program, so a read can skip the cache or pass its
own.

The handle also keeps what it has read of the mount table, and each call that
needs it checks it with one `listmount`. A mounted filesystem's options are read
when the filesystem is, so a mounted filesystem costs two system calls however
many mounts there are. Before a read says that a filesystem or snapshot is not
mounted, it asks the mounted filesystems, or snapshots, of the same pool for
their names again, once for each call or walk. This is needed because a rename
changes a mount's name without any mount event. It is enough because a rename
never moves a dataset to another pool or turns a filesystem into a snapshot.

It changes:

- filesystems and volumes, which it creates as `zfs create` does, checking
  their names and properties first. It makes missing ancestors on request, as
  `-p` does, but only once every check has passed. A volume is sparse unless
  `refreservation` is given, and `refreservation=auto` reserves what libzfs
  works out from the pool's vdevs. A new encryption root takes its key as
  `zfs create` takes one. As in `truenas_pylibzfs`, what it creates or clones
  is mounted only when the call asks.
- snapshots, which it creates in one transaction, by name or down a tree with
  exclusions. It destroys all of them or none, or each on its own, and on
  request deferred or with their clones. It holds them until they are released
  or only as long as the program keeps the hold, renames them, clones them, and
  rolls back to one, destroying the newer ones and their clones as `zfs rollback
  -r` and `-R` do. It promotes clones.
- trees of filesystems and volumes, which it destroys as `zfs destroy -r` and
  `-R` do, in channel programs, which need root. It releases their holds on
  request. Each failure comes back with its errno, and a held snapshot with its
  holds.
- mounts, which it makes and removes through the mount API of `truenas_ros`
  with the checks `truenas_pylibzfs` makes, and moves when a filesystem is
  renamed or a set changes its `mountpoint` or `canmount`.
- the properties of filesystems, volumes and snapshots, set or inherited, and
  those of pools, including their features. Before it sends anything, a
  setter refuses what libzfs refuses: what the property tables forbid, and the
  values the kernel would store without a check, such as a block size above
  the pool's largest, share options that libshare does not know, or a pool's
  `bootfs` in another pool. It refuses `copies=3` for an encrypted resource,
  whose blocks the kernel writes twice at most, at creation too, where libzfs
  does not check it. A number property takes `none` as libzfs does. A new
  `volsize` keeps a thick volume reserving what `refreservation=auto` gives
  for the new size, and `refreservation=auto` works on an existing volume, as
  `zfs set` does both. The flags of a filesystem's own mounts follow `atime`,
  `relatime`, `devices`, `exec`, `setuid` and `readonly`, as libzfs updates
  them.
- the limits on what users, groups and projects may use of a filesystem.
- encryption keys, which it loads, checks, unloads, changes and inherits as
  `zfs load-key` and `zfs change-key` do. Key material and wrapping keys stay
  in `memfd_secret` memory, as does each list that carries a key to the
  kernel, which is packed there in place. A call fails rather than put them
  anywhere else.
- pools, which it creates with the topology checks of `truenas_pylibzfs` and
  destroys, their vdevs, which it adds, attaches, replaces, detaches, removes,
  brings online and takes offline, and their scrubs, resilvers, trims, errors,
  dedup tables and feature upgrades.
- pools that it imports, under their own name, a new one or a temporary one, and
  with properties and features to set, and exports. Without `force` it refuses a
  pool that another host has or last had imported, as `zpool import` does. Each
  failure that `zpool import` tells apart is a variant of its own, such as the
  log devices that are missing or the features that the module lacks. It mounts
  nothing and loads no key.
- the labels of devices, which it clears as `zpool labelclear -f` does.

A destroy or export fails with `EBUSY` while anything that it would take away is
mounted, unless the call asks to unmount that first. Only a snapshot in
`.zfs/snapshot` is unmounted without asking, as the kernel unmounts it.

Each call that changes a pool or resource logs one line to the pool's history
after `truenas-rlibzfs: `, which `Zfs::open_with` changes or leaves out. The
line is the one `truenas_pylibzfs` logs for the change, or where it logs none,
the `zfs` or `zpool` command that makes it.

It replicates:

- streams that it sends byte for byte as `zfs send` writes them, full or
  incremental and with `-I`, `-R`, `-p`, `-w`, `-L`, `-c` and `-e`, with the
  estimate that `zfs send -n` prints and progress that another thread can
  read
- streams that it receives as `zfs receive` does with `-F`, `-s`, `-u`, `-o`
  and `-x`, a new origin or a new key, including what an incremental `-R`
  stream renames, destroys and promotes. Each failure whose libzfs text a
  caller can tell apart is a variant of its own, and mounts that failed and
  properties that were not received come back with the result.
- resume tokens, which it decodes with an inflate of its own and resumes the
  send of as `zfs send -t` does, and partial receives, which it aborts as
  `zfs receive -A` does
- snapshots from one place on the host to another, sent and received in one
  call, as `truenas_pylibzfs`'s `local_replicate` does in either of its modes

It does not create bookmarks, compare or redact snapshots, delegate permissions
as `zfs allow` does, split, checkpoint, initialize or rewind pools, share
filesystems, parse sizes such as `10G`, or apply the rules libzfs makes for
`zoned` filesystems.

`truenas_nvpair` depends only on `truenas_xdr`, the XDR engine of
truenas_ros_utils, which depends on nothing with its serde layer off.
`truenas_zfs_ioctl` and `truenas_rlibzfs` open every path but `/dev/zfs` through
`truenas_ros`, whose `memfd_secret` memory also holds the keys, and use
`bitflags` for the masks that say which parts of a pool or resource a call
wants. `truenas_rlibzfs` turns passphrases into keys with PBKDF2-HMAC-SHA1, as
libzfs does, and salts them with random bytes from OpenSSL through the `openssl`
crate. Its PBKDF2 is its own, over OpenSSL's SHA-1 through `openssl-sys`, so
that the passphrase and every state of the hash stay in `memfd_secret` memory,
where OpenSSL's PBKDF2 would copy the passphrase into its heap. Building it
needs `libssl-dev`. The MSRV is 1.100.1.

## The C library

`libtruenas_rlibzfs.so.1` offers `truenas_rlibzfs` to C. Each call has the
name, the arguments and the fields of its counterpart in Rust. A program
includes `truenas_rlibzfs.h`, which opens with the rules that they all keep and
names the header in `truenas_rlibzfs/` for each part of the library.

```c
static const char *const props[] = { "used" };
struct rlibzfs_walk_resources_args args = {
	.root = "tank", .props = props, .num_props = 1,
};
struct rlibzfs *zfs = rlibzfs_open(NULL);
struct rlibzfs_resources *list = NULL;
const struct rlibzfs_resource *res;

if (zfs != NULL)
	list = rlibzfs_walk_resources(zfs, &args);
if (list == NULL) {
	fprintf(stderr, "%s\n", rlibzfs_last_error()->text);
	return (1);
}
while ((res = rlibzfs_resources_read(list)) != NULL) {
	const struct rlibzfs_prop *used = rlibzfs_find_prop(&res->props, "used");

	if (used != NULL)
		printf("%s\t%" PRIu64 "\n", res->name, used->number);
}
if (errno != 0)
	fprintf(stderr, "%s\n", rlibzfs_last_error()->text);
rlibzfs_resources_close(list);
rlibzfs_close(zfs);
```

A call that fails returns NULL or -1 and sets `errno`. `rlibzfs_last_error()`
then has a code for the reason, the area that it is in, such as keys or pools,
a text, and the names of what failed. A listing works like `opendir()`,
`readdir()` and `closedir()`. Any other result is freed whole with
`rlibzfs_free()`.

```sh
cargo build --release -p truenas_rlibzfs_capi
```

builds `target/release/libtruenas_rlibzfs_capi.so`, which programs load under
its SONAME, `libtruenas_rlibzfs.so.1`.

```sh
dpkg-buildpackage -us -uc -b
```

builds the packages `libtruenas-rlibzfs1`, with the library,
`libtruenas-rlibzfs-dev`, with the headers and a file for `pkg-config`, and
`python3-truenas-rlibzfs`, with the Python library. It downloads the Rust
toolchain that `Cargo.toml` names. The release `master-nightly` has the packages
of the newest commit on `master`.

## The Python library

The Python module `truenas_rlibzfs` calls the C library through ctypes. Its
class `Zfs` has the calls that most programs need, and its module `abi` has the
whole C library. Both have type hints and docstrings.

```python
from truenas_rlibzfs import Zfs

zfs = Zfs()
zfs.create_resource(name="tank/data", props={"compression": "zstd"}, mount=True)
for resource in zfs.walk_resources(root="tank", props=["used"]):
    print(resource.name, resource.props["used"].number)
```

[`python/README.md`](python/README.md) says more.

## Examples

Three examples show resources, pools and events as the ZFS tools do, from the
crate alone. `zls` prints what `zfs list` prints. `zstatus` leaves out some of
`zpool status`, such as the progress of a removal, and `zevents -v` shows some
values only as numbers.

```sh
cargo run --example zls -- [-H] [-p] [-s] [RESOURCE...]  # zfs list
cargo run --example zstatus -- [-v] [POOL...]           # zpool status
cargo run --example zevents -- [-f] [-v]                # zpool events
```

## Testing

`AGENTS.md` lists the full gate. GitHub runs all of the tests below for each
pull request, each push to `master` and once a week, against the ZFS of each
TrueNAS train, but for the live tests of the Python library, which run against
that of master.

The nvlist differential tests compare the codec with libnvpair itself, built
from the ZFS source tree that `ZFS_SRC` names. A clone of a train's branch of
`truenas/zfs` will do.

```sh
export ZFS_SRC=/path/to/zfs
tools/nvoracle/build.sh
TRUENAS_RLIBZFS_NVORACLE="$PWD/target/nvoracle" cargo test --workspace
```

Without `TRUENAS_RLIBZFS_NVORACLE` those tests skip. With
`TRUENAS_RLIBZFS_REQUIRE_NVORACLE=1` a skip is a failure.

The checks of the copied structures, ioctl numbers and error codes read the
tree in `ZFS_SRC` too, and skip without it unless
`TRUENAS_RLIBZFS_REQUIRE_ZFS_SRC=1` is set. The property and feature tables are
compared with the ones that `tools/proporacle/build.sh` compiles from that
tree, named by `TRUENAS_RLIBZFS_PROPORACLE`, and
`TRUENAS_RLIBZFS_REQUIRE_PROPORACLE=1` makes that skip a failure too.

The live tests need `/dev/zfs`, `TRUENAS_RLIBZFS_REQUIRE_ZFS=1` to fail
rather than skip without it, and `TRUENAS_RLIBZFS_TEST_POOL` to name the
pools that `tools/fixture.sh` built. The fixture creates and destroys pools on
files under `/var/tmp`: one with the resources, snapshots, bookmarks, holds and
properties, and one for each vdev layout and pool state, including a degraded
pool, a pool with errors, and one whose history has wrapped.
`fixture.sh -d POOL` destroys them. The tests compare what the crates read and
change with the output of `zfs`, `zpool` and, where it is installed,
`truenas_pylibzfs`. A test that changes something changes only resources it
creates under the fixture's pool, or pools of its own on files, but for the
`events` tests, which set user properties on a fixture pool to raise events. A
stream the crate sends is compared byte for byte with `zfs send`'s, and a tree
it receives with the one `zfs receive` leaves from the same stream.

Some reads are refused to users other than root, so the live tests run once as
root and once as another user. `TRUENAS_RLIBZFS_REQUIRE_ROOT=1`,
`TRUENAS_RLIBZFS_REQUIRE_UNPRIVILEGED=1` and
`TRUENAS_RLIBZFS_REQUIRE_PYLIBZFS=1` turn the matching skips into failures,
and so does `TRUENAS_RLIBZFS_REQUIRE_SECRETMEM=1` for the tests that need
`memfd_secret`. `tools/vm/vm.sh` runs them both ways in a QEMU VM that boots a
train's TrueNAS kernel and ZFS and has its `truenas_pylibzfs`.

```sh
tools/vm/vm.sh setup
tools/vm/vm.sh start
tools/vm/vm.sh test
tools/vm/vm.sh stop
```

`tools/ctest/build.sh` builds the C library and a C program that calls every
function of it, `target/ctest/ctest`. The program checks what needs no kernel,
and with `live`, as root, also calls the module, on pools of its own. The
committed headers are compared with those that cbindgen 0.29.4 makes, where that
is installed. `TRUENAS_RLIBZFS_REQUIRE_CBINDGEN=1` makes the skip a failure.

The Python tests in `python/tests/` need pytest and load the library from
`target/ctest` too. Those in `python/tests/live/` are live tests, which
`tools/vm/vm.sh pytest` runs in the VM. They make pools on files, and compare
what `Zfs` reads from the pools of `tools/fixture.sh` with the output of `zfs`
and `zpool`.

The inflate of resume tokens is compared with the system's zlib through
`tools/zoracle/build.sh`, named by `TRUENAS_RLIBZFS_ZORACLE`, and
`TRUENAS_RLIBZFS_REQUIRE_ZORACLE=1` makes that skip a failure.

The fuzz targets in `fuzz/` cover the codec, the reading of a pool's history
and error log, the pools put together from labels, the inflate, resume tokens,
the records and headers of replication streams, and a receive against the fake
kernel.

```sh
(cd fuzz && cargo +nightly fuzz run history_read)
```
