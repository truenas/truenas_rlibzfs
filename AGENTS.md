# Working in this repo

## Charter

- `truenas_nvpair` depends only on `truenas_xdr` from truenas_ros_utils, with
  its default features, and so its serde layer, off. `truenas_zfs_ioctl`
  depends on it, on `truenas_ros` and on `bitflags`, which `truenas_ros` pulls
  in already. `truenas_rlibzfs` adds `openssl` and `openssl-sys` for
  passphrase keys. `truenas_rlibzfs_capi` depends on `truenas_rlibzfs` alone.
  The MSRV is 1.100.1. The Python library needs Python 3.12 or later and uses
  only the standard library.
- A new runtime dependency is a design decision that `Cargo.toml` justifies.
- `fuzz/` is a separate workspace that does not count against these rules and
  need not hold the MSRV.
- The crates create, destroy, snapshot, clone, rename, promote, roll back,
  hold, mount, send and receive resources, set their properties and the quotas
  of users, and change their keys. They create, destroy, find, import, export
  and upgrade pools, change their vdevs, scrub and trim them, clear their
  errors, set pool properties, and read and clear the labels of devices.
- The crates talk to the ZFS 2.4 module of the TrueNAS trains, on Linux 6.18
  or later. `ZfsDevice::open` refuses an older kernel, and any other ZFS
  release unless the caller opens the module with the `unsafe`
  `ZfsDevice::open_unchecked`, which still checks the kernel.
- One build is to support ZFS 2.4 and, once it is released, 2.5, telling
  them apart when it opens the module. An update runs the new release's
  userland in a chroot on the old release's kernel and module
  (`truenas_install` runs `update-grub` there), so a build meets the ZFS of
  the release before its own. Linux 6.18 is the floor because the TrueNAS
  releases before it run 6.12, which lacks `statmount` fields the crates
  need, such as a mount's source. Use nothing newer than 6.18 without a
  fallback.
- Open every path but `/dev/zfs` through `truenas_ros`, beneath a held
  directory with `openat2` and following no symlink, but for the files that
  libzfs opens by a path that a property names, and a vdev's path, which
  `whole_disk` reads through its symlinks, since the kernel opens the vdev by
  that path and `/dev/disk/by-*` names are symlinks. For the same reason a
  search for pools opens the paths it is given, and those in a directory,
  through symlinks but through no magic link (`search::open`). Take mount
  information from its `statmount` and `listmount`, never from `/proc`.
- `truenas_nvpair` forbids `unsafe`. `truenas_zfs_ioctl` denies it everywhere
  but `kernel/sys.rs`, and `truenas_rlibzfs` everywhere but
  `material/pbkdf2.rs`, which calls OpenSSL's SHA-1 on contexts in
  `memfd_secret` memory. `truenas_rlibzfs_capi` allows it, since C passes
  pointers. The tests of the others allow it only for a global allocator that
  counts or inspects heap blocks, and for OpenSSL's allocator hooks (`heap.rs`,
  `program.rs` and `pack_into.rs` in `crates/*/tests/`).
- Expose internals to fuzz targets through a `#[cfg(feature = "__fuzz")] pub
  mod fuzz` module beside the code instead of widening real visibility.
- Add no compatibility code for consumers that do not exist.
- `Cargo.lock` is committed.

## Files

- The workspace is MIT throughout. `LICENSE` holds the text, and every member
  inherits `license.workspace = true`.
- Each source file, manifest, script and workflow opens with this two-line
  SPDX header.

  ```rust
  // SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
  // SPDX-License-Identifier: MIT
  ```

- `#` replaces `//` in TOML, YAML, shell and Python.
- The copyright line matches `LICENSE` verbatim.
- Prose files (`README.md`, `AGENTS.md`, `CLAUDE.md`) and `LICENSE` itself
  carry no header.

## Layout

- `crates/truenas_nvpair/` holds the nvlist codec. Its `README.md` limits it to
  the layer between ioctl bytes and typed structs.
- `crates/truenas_zfs_ioctl/` holds one call for each ioctl, typed only as
  far as the ioctl is, and behind its `__testing` feature the fake kernel that
  the tests of all the ZFS crates use.
- `crates/truenas_rlibzfs/` holds the typed model: defaults and inheritance,
  status explanations, setters, mount flags and keys.
- `crates/truenas_rlibzfs_capi/` holds the C library `libtruenas_rlibzfs` and
  its header, `include/truenas_rlibzfs.h`, which includes its parts from
  `include/truenas_rlibzfs/`.
- `python/` holds the Python library `truenas_rlibzfs`, which calls
  `libtruenas_rlibzfs` through ctypes. `mkabi.py` makes the modules of
  `truenas_rlibzfs/abi/` from the C headers. `tests/live/` holds its live tests.
- `crates/*/tests/` hold the live tests, and tests that need no ZFS module, such
  as those of the codec. A test changes only the resources and pools it creates.
- `crates/truenas_rlibzfs/examples/` holds `zls`, which prints what `zfs list`
  prints, and `zstatus` and `zevents`, which print most of what `zpool status`
  and `zpool events` do.
- `tools/nvoracle/` builds a test oracle from libnvpair's source.
- `tools/proporacle/` builds a test oracle that dumps the property and feature
  tables of a ZFS tree.
- `tools/zoracle/` builds a test oracle that deflates and inflates with the
  system's zlib.
- `tools/ctest/` holds the C program that tests `libtruenas_rlibzfs` as a
  client of it.
- `debian/` builds the packages `libtruenas-rlibzfs1`, `libtruenas-rlibzfs-dev`
  and `python3-truenas-rlibzfs`.
- `tools/vm/vm.sh` boots the TrueNAS kernel and ZFS of a train in QEMU. Its
  `test` runs the tests of the ZFS crates there as root and as `nobody`, against
  the pools that `tools/fixture.sh` builds, and the C program as root. Its
  `pytest` runs the live tests of the Python library as root. It installs the
  train's `truenas_pylibzfs` for the tests that compare with it.
- `fuzz/` holds the fuzz targets.
- The reference tree is the `truenas/zfs` fork.
- `ci.yml` runs all that needs no `/dev/zfs`: the lints, the tests, the C
  program and the Python tests, and each fuzz target for a short time. It checks
  the copied structures and the tables against the ZFS branch of each train.
- `qemu-test.yml` runs `vm.sh test` for each train and `vm.sh pytest` for one,
  since the C program calls the whole C library on each. It is the authority for
  every ioctl.
- Both also run each week, since ZFS, the kernel and Rust change without a
  commit here. Each names the trains in its matrix.
- `debs.yml` builds the packages, compiles the C program and runs the Python
  tests with them and, for a push to `master`, publishes them as the prerelease
  `master-nightly`.

## Settled decisions

Do not change these without a new reason. Each line names the code where its
reasoning lives.

### nvlist codec

- Ioctls take and return native lists (`put_nvlist`,
  `module/zfs/zfs_ioctl.c`). XDR is for the header of a replication stream,
  which libzfs packs with `NV_ENCODE_XDR` (`send_prelim_records`,
  `lib/libzfs/libzfs_sendrecv.c`), so a header written here reads back in
  `zfs receive` (`NvList::pack_xdr`). ZFS also writes XDR to the labels of
  devices and to cache files, which are only read.
- A stream decodes in either byte order (`NvList::unpack_prefix`).
- A top-level version other than 0 is refused although libnvpair keeps it
  (`NvList::unpack_prefix`).
- Lists nest at most 20 deep when packed and 100 deep when unpacked
  (`KERNEL_MAX_DEPTH`, `DECODE_MAX_DEPTH`).
- Decoding keeps every pair. Under `NV_UNIQUE_NAME` alone a lookup sees only
  the newest pair of a name (`NvList::lookup_opt`).
- Adding or removing a name drops every pair with it, including older copies
  a decoded stream repeated. libnvpair leaves those in the list, hidden from
  lookups (`nvlist_remove_all`). The kernel never sends such a stream
  (`NvList::add_bytes`).
- Ioctl results go from bytes to an `NvList` and then to typed structs. Typed
  code fills each struct in one pass over its list. That is faster than
  looking up each name, even through an index, so `NvList` keeps a plain
  vector and a lookup scans it. A list with no size limit that is looked up by
  name becomes a std map in the typed layer.
- Ioctl arguments go the other way: typed code appends each pair with
  `NvList::push` and packs the list. The fields of a struct and the keys of a
  map are distinct already, so the scan that `add` does to replace a repeated
  name is skipped.
- A string array keeps its strings back to back in one buffer, laid out as
  they are on the wire (`CStrings`).
- A list can be packed into a buffer the caller owns, with no allocation, so
  that a list that carries a key is packed in secret memory and nowhere else
  (`NvList::pack_native_into`).

### Ioctls

- A retry after `ENOMEM` sends the original input again. The kernel copies
  `zfs_cmd_t` back even when it fails, so a list ioctl's copy has moved its
  cookie past the entry that did not fit (`Kernel::call`; `zfs_do_list_ioctl`,
  `lib/libzfs/libzfs_iter.c`).
- The output buffer grows only when the kernel reports that it needs more
  than it had, so an `ENOMEM` of the kernel's own comes back to the caller
  (`Kernel::call`).
- An import is sent once, with a buffer far larger than its answer, because
  the kernel copies the answer out after the import, and an import sent again
  would fail with `EEXIST` (`ZfsDevice::pool_import`; `zfs_ioc_pool_import`).
- A call that can return part of a structure takes a mask of the parts it
  wants, as `statx` does, and the answer reports the parts it got. A part the
  object does not have is missing from the answer rather than an error
  (`ObjsetMask`, `ResourceMask`, `PoolMask`).
- An empty mask still looks the object up, as `statx` does. Existence is read
  from the fixed statistics that `ZFS_IOC_OBJSET_STATS` returns without the
  property list (`zc_simple`; `zfs_ioc_objset_stats_impl`,
  `module/zfs/zfs_ioctl.c`). A pool is looked up by its root dataset, and the
  list of every pool's configuration (`ZFS_IOC_POOL_CONFIGS`) is read only for
  a pool the kernel cannot open (`Zfs::pool_exists`).
- `ZfsDevice::open_unchecked` is `unsafe` because the kernel copies
  `zfs_cmd_t` back out at the size of its own release (`zfsdev_ioctl`,
  `module/os/linux/zfs/zfs_ioctl_os.c`).
- An ioctl call sends what the ioctl takes, checks nothing that the kernel
  does not, and fills in no defaults (the `truenas_zfs_ioctl` crate docs).
- A call with options takes one argument struct with public fields, which
  derives `Default` where its fields allow and is never `#[non_exhaustive]`,
  so that a new option changes no signature. A call that takes only one or
  two names takes them as arguments (`SetPropsArgs`, `unload_key`).
- An ioctl that names each item it failed returns `Error::ItemsFailed` with
  the kernel's error list and the count of failures the kernel left out of it
  (`N_MORE_ERRORS`; `nvlist_smush`, `module/zfs/zfs_ioctl.c`). The kernel
  copies the output list out of a failed ioctl too (`zfsdev_ioctl_common`), so
  the list is kept (`Kernel::new_style_raw`). Whether the other items took
  effect is the ioctl's: `ZFS_IOC_SET_PROP` sets each property on its own,
  while a snapshot or destroy of several snapshots is all or nothing. Each
  call's doc says which.
- A list that carries a wrapping key is packed straight into `memfd_secret`
  memory, with zeros where the key goes, and the key is copied over them from
  its own secret memory. No part of the payload is packed anywhere else first,
  a pool's configuration included (`secret_payload`). `tests/heap.rs` watches
  the heap for the key and for the packed list.

### Typed model

- Names follow `truenas_pylibzfs`: a resource is a filesystem, volume or
  snapshot (`ZFSResource`), and its type is a `ZfsType` (`ZFSType`). Dataset
  means a filesystem, as in `ZFSDataset` and a pool's root dataset, so a name
  never uses it for the general case. Resource properties are `ZfsProp`
  (`ZFSProperty`, `zfsprops(7)`). The key calls keep names that say what they
  do (`load_encryption_key`, not `ZFSCrypto`'s `load_key`).
  `truenas_zfs_ioctl` keeps the kernel's names (`dataset_list`,
  `SnapshotListArgs::dataset`).
- A listing is an `Iterator` of `Result`, never a callback (`Pools`,
  `Resources`, `Walk`, `RootFilesystems`, `UserSpaces`, `History`, `Events`,
  `ImportablePools`). One that reads through a kernel cursor (`Resources`,
  `UserSpaces`, `History`, `Events`) ends after its first error, as the cursor
  cannot move past it, but `Events` goes on after `EINTR`, which leaves its
  place. `Pools`, `RootFilesystems` and `ImportablePools` go on with the next
  pool and `Walk` with the rest of the tree, as `zpool list` and `zfs list -r`
  go on.
- A resource destroyed between its listing and the read of its properties is
  left out and the list goes on, as the kernel skips one destroyed before its
  stats are read (`ObjsetList::next`; `zfs_ioc_dataset_list_next`,
  `module/zfs/zfs_ioctl.c`).
- Defaults, sources and derived values of properties follow `zfs_prop_get`
  and `get_numeric_property` rather than the kernel's raw list
  (`resource_props`; `lib/libzfs/libzfs_dataset.c`).
- A read takes the set of properties it wants and sends only the ioctls that
  the set needs: the fixed statistics alone for `type`, `guid`, `createtxg`
  and `origin`, the whole property list for any other property, since the
  kernel builds no subset of it (`zfs_ioc_objset_stats_impl`,
  `module/zfs/zfs_ioctl.c`), `ZFS_IOC_OBJSET_ZPLPROPS` for the properties a
  filesystem fixed at creation, the mount table for `mounted` and the
  properties a mount overrides, and the pool's alternate root for
  `mountpoint` (`Want::raw`, `mount_parts`). A member that does not apply to
  the kind of resource is left out of the answer.
- A property that a mount contradicts is reported with the mount's value and
  `Source::Temporary`, as `get_numeric_property` does it
  (`lib/libzfs/libzfs_dataset.c`): the first mount of the name in listmount
  order, as `libzfs_mnttab_find` takes the first in its table, and option names
  matched whole, as `hasmntopt` matches them (`MountOptions::shows`). The
  names come from statmount's attributes, superblock flags and ZFS's own
  options, never from procfs. statmount leaves out the superblock's `mand`
  flag, so a filesystem remounted with `mand` by hand keeps its own `nbmand`.
  The setters build a mount's flags from the stored values
  (`Zfs::stored_resource`), as `zfs_add_options_setattr` does
  (`lib/libzfs/os/linux/libzfs_mount_os.c`), so that a mount's current state
  never feeds back into them.
- The `Zfs` handle keeps what it has read of the mount table
  (`MountTable`), for reads and for the calls that unmount a resource or
  change its mounts. A call or walk takes it out for as long as it needs it
  (`MountLookup`, held by `Shared`), so no lock is held across a system call,
  and a read made meanwhile reads the mount table itself. The table holds the
  mounts in listmount order, which is by age (`listmnt_next`,
  `fs/namespace.c`), the superblock of each mount of ZFS, which never
  changes, and the name that each superblock showed when it was last asked.
  The first mount of a name is the one `libzfs_mnttab_find` takes
  (`lib/libzfs/libzfs_dataset.c`).
- Three checks keep the mount table exact:
  - A call that needs the table lists the mounts first. Mount IDs are never
    reused, so the list shows exactly which mounts came and went, and the
    table keeps what it knows of the others. The device number of a
    superblock is reused once its last mount went, so a name goes with the
    mount that was asked for it (`MountTable::check`).
  - The statmount that reads a mount's options also checks its name.
  - Before a call takes a name for not mounted, it asks the superblocks that
    could have taken the name for their names again, once for each call or
    walk (`MountTable::refresh`). ZFS names a mount when asked
    (`zpl_show_devname`, `module/os/linux/zfs/zpl_super.c`), so a rename
    moves a name with no mount event. Every mount of a dataset shows the
    same name, since mounting it again reuses its superblock
    (`zpl_test_super`).
- Only the superblocks of the name's pool and kind are asked (`family`). A
  rename keeps a dataset in its pool (`dsl_dir_rename_check`,
  `module/zfs/dsl_dir.c`), and a snapshot a snapshot of the same filesystem
  (`zfs_ioc_rename`). A filesystem renamed to a name with an `@` would show
  as `pool/a/@b`, which no read can name.
- What the mount table costs: a mounted filesystem takes one listmount and
  one statmount. A name that is not mounted takes a statmount for each
  mounted superblock of its pool and kind, which for a snapshot is seldom
  any. Every mount of a resource takes one statmount each on top, since they
  share its superblock (`MountLookup::mounts_of`), and every mount beneath a
  filesystem or in a pool one for each mount in the pool
  (`MountLookup::mounts_in`). The table never asks other filesystems for their
  options, which for overlayfs run to kilobytes. Within a walk, a filesystem
  that is mounted, or renamed onto a name, after the walk last looked for that
  name is missed, as `zfs list` misses it.
- The named property sets are those of `truenas_pylibzfs`'s `property_sets`,
  built in `const` code from the tables' flags as pylibzfs picks them
  (`ZfsProp::select`, `PoolProp::select`), and checked against pylibzfs
  itself (`the_named_sets_match_truenas_pylibzfs`).
- The properties that `zfs get all` and `zpool get all` hide are not members
  of the public enums, so no read returns them and the setters refuse them as
  unknown. Their descriptors stay in test-only tables at their kernel index,
  so the table tests still compare every property (`HIDDEN`). The few a caller
  needs come from the fixed statistics (`ObjsetStats`) or from the raw list
  (`Zfs::largest_block`).
- No read asks for `dedupcached`. The kernel computes it only when a read names
  it, and reads every indirect block of the pool's dedup tables to do so
  (`dmu_object_cached_size`, `module/zfs/dmu.c`). A unit test in which a read
  names any property fails (`Zfs::fake_logging`).
- The pools' alternate roots are cached in `Zfs` for one generation of the
  pool namespace. Each use checks the generation with `ZFS_IOC_POOL_CONFIGS`
  and no output buffer, which costs the kernel a compare until the
  generation moves (`spa_all_configs`, `module/zfs/spa_config.c`). Only
  creating and importing a pool set an alternate root. Creating, destroying,
  a writable import and an export move the generation
  (`spa_write_cachefile`), but a read-only import (`spa_import`) and
  `zpool export -F` (`spa_export_common`) do not. An import drops its pool
  from the cache of its own handle (`Zfs::forget_altroot`). A pool that
  something else exported with `-F` and imported read-only under the same name
  keeps its old alternate root in the cache until the generation next moves,
  as `Altroot::Cached` says.
  `Altroot::Fresh` and `Altroot::Known` bypass the cache (`Zfs::altroot`).
  The cache's lock is never held across an ioctl.
- The host id comes from the `spl` module's parameters rather than
  `/proc/sys/kernel/spl/hostid` (`system_hostid`).
- Of the variables that libzfs reads, only `ZFS_HOSTID` and
  `ZPOOL_STATUS_NON_NATIVE_ASHIFT_IGNORE` change what the crate reports
  (`system_hostid`, `Zfs::pool`).
- The files that a pool's `compatibility` property names are opened as
  `zpool_load_compat` opens them, from either directory and following
  symlinks but no magic link, because the shipped directory links one name to
  another and the property may name an absolute path (`load_compat`).
- The library returns typed values and leaves the CLI's text to the
  examples, which port some of its printing (`examples/common/mod.rs`). Status
  explanations are the exception, as the text of `print_status_reason` with
  each part on one line and three typos fixed (`explain`).
- A setter refuses read-only and set-once properties, values of the wrong
  kind or not in the table, and text longer than libzfs takes, before it sends
  anything, because the kernel stores a read-only property as given (`encode`;
  `zfs_set_prop_nvlist`). It also refuses what `zfs_valid_proplist` and
  `zpool_valid_proplist` refuse and the kernel would store as given or refuse
  without a reason (`resource_rule`, `pool_rule`), reading the pool or the
  resource only for a value whose check needs it (`refuse_oversized_blocks`,
  `encrypted`). `copies=3` is refused for an encrypted resource at creation
  too, where libzfs does not check it, because the kernel stores it and writes
  two copies (`dmu_write_policy`, `module/zfs/dmu.c`).
- A new resource's name is checked as `zfs_validate_name` and
  `entity_namecheck` check it, in libzfs's words, and the proporacle compares
  the verdicts with zcommon's own (`name_error`). A create checks everything
  it can before it makes a missing ancestor. A read checks the name it is
  given as `zfs_open` does before it asks the kernel (`read_resource`), and
  the public checks add `truenas_pylibzfs`'s refusal of a trailing space
  (`check_resource_name`, `check_pool_name`).
- The pool setter checks the kind of every value because the kernel panics on
  a user property or `compatibility` whose value is not a string
  (`SetPoolPropertiesArgs::set`; `spa_prop_validate`, `module/zfs/spa.c`).
- After a set or inherit of `atime`, `relatime`, `devices`, `exec`, `setuid`
  or `readonly`, the flags of the filesystem's first mount, or of every mount
  of a legacy one, follow the values read back, as `zfs_mount_setattr` sets
  them (`update_mount_flags`; `lib/libzfs/os/linux/libzfs_mount_os.c`),
  without a remount. Nothing is reshared.
- Key material is read, checked and turned into a wrapping key as libzfs does
  it, with PBKDF2-HMAC-SHA1 and random bytes from OpenSSL, and the defaults
  follow `truenas_pylibzfs`: no default key format, material or a location but
  not both, and 1,300,000 PBKDF2 iterations as the default and the minimum
  (`material.rs`; `derive_key`, `lib/libzfs/libzfs_crypto.c`). libzfs passes
  the iterations to OpenSSL as a C `int`, so a key is loaded with them cut as
  libzfs cuts them, and a new passphrase takes at most `i32::MAX`.
- Key material and wrapping keys stay in `memfd_secret` memory, and a call
  fails without it rather than use other memory (`WrappingKey`, `Material`).
  OpenSSL's PBKDF2 copies a passphrase into its own heap and `openssl`'s
  `Sha1` keeps its context on the stack, so the crate's own PBKDF2 calls
  OpenSSL's SHA-1 on contexts in `memfd_secret` memory (`material/pbkdf2.rs`).
  `tests/heap.rs` watches what Rust allocates for keys and checks that OpenSSL
  allocates nothing while it derives one.
- A key file is opened as libzfs opens it, following symlinks, because its
  location is an absolute path that a property names (`material::read`).
- The crates have no libzfs or lzc layer to mirror. Each capability is one
  call over the ioctls it needs, named for what it does (`Zfs`).
- Errors are typed. What the crate refuses before it sends anything is a
  variant with its reason (`ResourceRefusal`, `PropertyRefusal`,
  `KeyRefusal`, `PoolRefusal`, `DeviceRefusal`), and a kernel failure keeps
  its errno (`Error::Ioctl`).
- The kernel refuses a scan with the same `EBUSY` whatever is in its way. The
  crate then reads the pool's configuration to find out what that is, so that a
  scan that works costs no read (`Zfs::scan_refused`).
- Snapshots come in the kernel's order unless the caller asks for another,
  since any other order holds the whole list before the first snapshot comes
  (`SnapshotOrder`).
- Text that the kernel would cut at a NUL byte is refused, such as a
  passphrase (`KeyRefusal::NulInPassphrase`) and a history prefix
  (`Zfs::from_device`). The prefix has no length limit of the crate's own.
- A property that another field of a create's arguments gives is refused
  among its properties: a volume's `volsize`, the key properties of a new
  encryption root and a received clone's `origin`
  (`PropertyRefusal::GivenByArgs`).
- A key is read from a `file://` location only. The crates fetch nothing, so
  an `https://` location, which libzfs fetches with curl, can be set but not
  loaded from (`KeyRefusal::UnsupportedLocation`).
- What an event is about has fields beside the list of its pairs, because a
  program in an interpreted language has no libnvpair to read the list with. The
  record that an event of a pool's history tells of is a `HistoryRecord` too,
  though its pairs have other names there (`Event`, `HistoryRecord::of_event`;
  `spa_history_log_notify`, `module/zfs/spa_history.c`).
- User accounting is read a batch at a time, as `zfs userspace` reads it. A
  figure that needs a feature the pool lacks has no entries, as in libzfs
  (`Zfs::user_space`). The SMB domain that the kernel returns with each ID is
  left out, because ZFS on Linux makes only POSIX IDs (`zfs_fuid_create`,
  `module/zfs/zfs_fuid.c`).
- The figure of one ID is read alone, because the kernel lets users read their
  own and those of their groups, but no list. One that needs a feature the pool
  lacks is an error, since 0 would say that nothing is used (`Zfs::user_quota`).
- A pool's history leaves out the internal records unless the caller asks for
  them, as `zpool history` does, because a program in an interpreted language
  pays for each record that it passes over. Other filters are left to the
  caller, since the history is an iterator (`PoolHistoryArgs`).
- The queues and histograms of a vdev's I/O are the kernel's own counts, as
  `iostat(extended=True)` of `truenas_pylibzfs` returns them. Averages and
  rates are left to the caller (`VdevIoStats`).
- Vdevs are named as `zpool_vdev_name` names them in TrueNAS's build, which
  keeps a whole disk's partition (`TRUENAS_SCALE_NEVER_WHOLEDISK`). The links
  in a path are followed one component at a time through descriptors, as
  `realpath` follows them (`Vdev::name`, `real_path`).
- Files' DOS attributes are out of scope, since `truenas_ros` reads and sets
  them (`fget_zfs_attrs`, `fset_zfs_attrs`). So are the kstats, which only
  procfs has (`kstat_create`, `module/os/linux/spl/spl-kstat.c`).

### Labels, importing and exporting

- A search reads the labels in the directories of `zpool import -s`, or at the
  paths it is given. It asks neither libblkid nor udev, which would each be a
  dependency, so a device found at another path loses its enclosure slot and
  its physical path, and a partition its device id, since only udev knows the
  new ones (`fix_paths`; `update_vdev_config_dev_strs`,
  `lib/libzutil/os/linux/zutil_import_os.c`).
- The newest label of a pool gives its name, state and host as well as the
  number of its top-level vdevs, so that a stale device does not name a pool
  that was renamed or exported since. libzutil takes them from the first
  top-level vdev that it comes across (`pool_config`; `get_configs`,
  `lib/libzutil/zutil_import.c`).
- A label that lacks what ZFS writes, or counts more than 4096 top-level vdevs,
  is no part of a pool, because the kernel allocates memory for each vdev that
  a configuration names (`Member::new`).
- A block device that something else holds is passed over, as libzutil passes
  over the disks beneath a multipath device (`Device::is_free`;
  `zpool_find_import_impl`).
- A pool that the kernel cannot describe is an error in its turn, where
  libzutil leaves it out (`ImportablePools`).
- An import without `force` refuses a pool that another host has or last had
  imported, as `zpool import` does and `truenas_pylibzfs` does not, because
  two hosts that import one pool destroy it (`host_refusal`;
  `zfs_force_import_required`, `cmd/zpool/zpool_main.c`).
- An import refuses the properties that the kernel would drop without a word,
  which with `readonly` are all but `altroot` and `cachefile`, and those that
  it would refuse only after it loaded the pool (`check_import_properties`;
  `spa_import`, `module/zfs/spa.c`).
- An import mounts nothing and loads no key. What failed one comes from the
  errno and the `load_info` that the kernel copies out with it
  (`ImportError::new`).
- `clear_vdev_label` writes over a label only where ZFS wrote one, as
  `zpool_clear_label` does, and over the header of a cache device only where
  that still is one, all of which it clears, where libzfs clears the first 512
  bytes of whatever is there (`clear_cache_header`).

### Changes

- Each call that changes a resource or pool logs one line. It is the line
  `truenas_pylibzfs` logs for the change outside its lzc module, or where
  that logs none, the `zfs` or `zpool` command that makes it (`zfs snapshot`,
  `zfs hold`). The crates have no lzc layer, so no line names an lzc call.
- The line goes in one `ZFS_IOC_LOG_HISTORY` after the call's last successful
  ioctl and on the same thread, because the kernel logs to the pool of the
  thread's last logged ioctl (`Zfs::log`; `zfs_ioc_log_history`,
  `module/zfs/zfs_ioctl.c`). A call that fails logs nothing. The destroy or
  export of a pool takes its line with it, as the pool is gone afterwards
  (`zc_history`), and a pool imported read-only takes none.
  `truenas_zfs_ioctl` never logs on its own.
- A trim of a whole pool leaves out the devices that cannot trim, unless it is
  to erase, and a suspend or cancel of one leaves out the devices with no trim
  to stop (`PoolTrim::leaves`). The kernel would do the others and fail for
  these, as the `zpool trim` of ZFS 2.4 does, and it takes no history line
  after an ioctl that failed (`zfsdev_ioctl_common`,
  `module/zfs/zfs_ioctl.c`). A device that is not open is sent, so that the
  call fails for it.
- A destroy or export unmounts nothing unless the caller asks, where `zfs
  destroy` and `zpool export` always unmount, so that no call takes away by
  mistake what somebody uses. A mount refuses a whole tree or pool before
  anything is changed, and the error has every mount point
  (`DestroyResourceArgs::unmount`, `ResourceRefusal::Mounted`,
  `PoolRefusal::Mounted`).
- The mounts of a pool are looked for before its destroy or export is sent,
  because the kernel logs either to the pool's history before it refuses it
  (`Zfs::unmount_pool`; `zfs_ioc_pool_destroy`, `module/zfs/zfs_ioctl.c`).
- A snapshot in `.zfs/snapshot` refuses no call. The kernel mounts it there when
  somebody looks into it, and unmounts it itself before it destroys it
  (`zfs_ioc_destroy_snaps`, `module/zfs/zfs_ioctl.c`). A channel program does
  not, so the crate unmounts it first (`ResourceMount::in_snapdir`).
- A destroy of a resource on its own is sent before its children, snapshots and
  mounts are looked for, because looking takes system calls that few destroys
  need, and the kernel refuses a resource that has any of them with `EBUSY` or
  `EEXIST` (`Zfs::destroy_alone`; `dsl_destroy_head_check_impl`,
  `module/zfs/dsl_destroy.c`). It changes nothing then, unless a filesystem with
  children also has an interrupted receive, whose hidden `%recv` it destroys
  before it refuses (`zfs_ioc_destroy`, `module/zfs/zfs_ioctl.c`). So the
  children and snapshots of a resource with an interrupted receive are looked
  for first.
- A recursive destroy runs in channel programs of the crate's own, one
  transaction group for each ten thousand names, which go on past a failure and
  return every failure (`destroy_in_programs`, `resource/destroy/program.lua`).
  `truenas_pylibzfs`'s Lua is LGPL-3.0 and is not copied.
- The program destroys a name only while it has the GUID the walk read. A
  resource destroyed and created again under its name since then is left.
  The walk read only what an earlier transaction group made. The kernel oopses
  in the next sync when a program destroys what its own transaction group
  made (`zcp_synctask_destroy`, `module/zfs/zcp_synctask.c`).
- Create and clone mount nothing unless asked, as in `truenas_pylibzfs`, and
  a receive mounts unless asked not to, as `zfs receive` does
  (`CreateResourceArgs::mount`, `ReceiveArgs::mount`).
- A resource on its own is mounted without a look at the mount table, because
  finding that a name is not mounted takes a system call for each mounted
  filesystem of its pool. The kernel is asked to refuse a second mount
  (`FSCONFIG_CMD_CREATE_EXCL`; `sget_fc`, `fs/super.c`), and the resource is
  looked for only when something refuses its mount. The kernel also refuses one
  that only another mount namespace mounts, which is then mounted without that
  flag. A missing mount point is made after the superblock, so that a refused
  mount leaves no directory behind. What a rename or a change of `mountpoint`
  unmounted is mounted again in the same way (`mount_one`).
- An unmount checks which mount is at its mount point by the path and opens
  nothing, because a process that another thread starts meanwhile has a copy of
  each descriptor until it runs its program, and that copy would keep the mount
  busy (`mount_id_at`).
- Unmounting leaves keys loaded unless the caller asks for them to be
  unloaded, where `truenas_pylibzfs` unloads them unless told not to
  (`UnmountResourceArgs::unload_key`).
- A release of a tag that a snapshot does not have is refused before it is
  sent, as `truenas_pylibzfs` refuses it. A release that another caller made
  first counts as done and logs nothing (`ResourceRefusal::NoSuchHold`).
- The names of snapshots to destroy are sent without a read of each, because the
  kernel skips those that do not exist (`zfs_secpolicy_destroy_snaps`,
  `module/zfs/zfs_ioctl.c`). The history line has all the names given, as `zfs
  destroy` logs its command as it was typed (`Zfs::destroy_snapshots`).
- A destroy of several snapshots is all or nothing, as the kernel's is,
  unless the caller asks for each to go on its own, which runs the crate's
  destroy program and so needs root (`DestroySnapshotsArgs::independently`).

### Replication

- A stream is written record for record as libzfs writes it, so that it is
  byte for byte the one `zfs send` writes (`send.rs`; `zfs_send_cb_impl`,
  `lib/libzfs/libzfs_sendrecv.c`).
- A descriptor that is not a pipe is written through a pipe and a thread that
  copies it, as `lzc_send_wrapper` does (`with_output`). That pipe keeps the
  default size, as a shell pipeline's does.
- `local_replicate` sizes its pipe before the sender writes to it, since the
  kernel can leave a writer asleep on a pipe resized while it holds data. The
  size is `LocalReplicateArgs::pipe_size`, 1 MiB as `truenas_pylibzfs` asks
  for unless the caller asks otherwise, and a size the kernel refuses gives
  way to 1 MiB (`set_pipe_size` in the ioctl crate's `kernel/sys.rs`).
- A receive makes libzfs's checks in libzfs's order before the kernel reads
  the stream, and each refusal whose libzfs text a caller can tell apart is a
  variant of `ReplicationError` (`recv/one.rs`; `zfs_receive_one`).
- A resume token is decoded by the crate's own inflate, with no dependency on
  zlib, and refused when its list would unpack past 1 MiB
  (`ResumeToken::decode`, `MAX_TOKEN_LIST`; `inflate.rs`).
- A received property is left out and reported when its name with
  `$inherit` reaches `ZAP_MAXNAMELEN`. The kernel would drop it without a word
  when the name with `$recvd` is too long, and otherwise store it and then
  fail every read of the resource's properties (`is_receivable_name`;
  `dsl_prop_set_sync_impl`, `module/zfs/dsl_prop.c`).
- A cancel of `local_replicate` is checked before the call starts and each
  time a thread of the call's own moves part of the stream from the send's
  pipe to the receive's, so only a call given a cancel pays for that thread
  (`ReplicationCancel`, `relay`).
- `local_replicate` receives on the calling thread what a thread of its own
  sends. The receive's error wins, as in `truenas_pylibzfs`, unless the
  receive failed on a stream that the send cut short or left malformed by
  failing with an error other than `EPIPE` (`cut_short`). A `-R` or `-I`
  send that fails part way still writes the compound stream's end record, so
  the receive then fails its checksum. The call's own threads block the
  `SIGPIPE` that the kernel sends to a send whose pipe lost its reader
  (`spawn_writer`).

### C library

- The library has the name of the Rust crate, `libtruenas_rlibzfs`, and what it
  declares starts with `rlibzfs_`. Cargo builds it as
  `libtruenas_rlibzfs_capi.so`, because `cargo doc` refuses two libraries of one
  name in a workspace. Installing it gives it its own name (`debian/rules`).
- A call has the name, the arguments and the fields of its counterpart in
  Rust. The rules that every call keeps open the header
  (`include/truenas_rlibzfs.h`).
- A program includes `truenas_rlibzfs.h` alone, which is written by hand.
  cbindgen makes each of its parts from the modules that `tests/header.rs` lists
  for it, and they are committed. The documentation of the crate's public items
  is written for C.
- The crate turns on `__exhaustive`, so a field or variant that the library
  gains fails its build until it has a form in C.
- An argument that is a `bool` or an enum is a `MaybeUninit`, and so is a state
  of the kernel's, because C puts any number into them and a Rust `bool` or enum
  with an unlisted one is undefined behaviour (`take::listed`).
- Errors work as in libc: NULL or -1, with `errno`. Each reason that the Rust
  errors tell apart has a code, which keeps its number (`rlibzfs_code`). Its
  name and number start with those of its area, such as keys or pools
  (`rlibzfs_area`).
- A result is one block with all that it points to, which `rlibzfs_free()`
  frees. What is not the program's to free is `const` in the headers (`Owned`).
- Listings work like `opendir()`, `readdir()` and `closedir()`. Only the one of
  user space can also be read an array at a time, because its items are so small
  that a program in an interpreted language would spend more on the calls than
  on them (`rlibzfs_user_spaces_read_many`).
- A change returns 0 or -1. What it has to report goes to a last argument, which
  a program can leave NULL (`call::report`).
- An enum with fields of its own becomes an enum and one flat struct, which
  refuses a field that the choice does not use, since a program that forgot to
  set the choice would otherwise get another one (`rlibzfs_snapshot_selection`).
- No field and no argument has a name that Python reserves, such as `from`,
  because the Python library uses the same names.
- A receive refuses a property that is both to be set and to be left out, as
  `zfs receive` does, because two arrays do not say which one came last
  (`refuse_both`).
- An item of the pools that a search found carries the library's own form of the
  pool, which an import takes, so the program imports it while the listing is
  still at it (`rlibzfs_importable_pool`).
- A key goes from the program's memory straight into `memfd_secret` memory
  (`key::given`). The program wipes its own copy.
- What a method of the library tells of a result is a field in C, such as a
  vdev's name and class (`rlibzfs_vdev`). The name of a state comes from a
  function (`rlibzfs_vdev_state_name`), and an nvlist is packed for libnvpair to
  read (`rlibzfs_nvlist`).
- The ABI is not frozen until a program outside this repo uses it. After that,
  an incompatible change raises `RLIBZFS_ABI_VERSION`, which names the library's
  file and so its package.
- `debian/libtruenas-rlibzfs1.symbols` lists each exported function with the
  version that it came with, which a program's package then depends on.

### Python library

- It has two layers. `abi` declares the whole C library as it is, and `Zfs` has
  the common calls. It follows the C library, not `truenas_pylibzfs`.
- `mkabi.py` makes the declarations from the C headers, comments included. So
  the comment of a C field whose text can be NULL has to say NULL, which gives
  the field the type `bytes | None` (`hint`).
- `Zfs` inherits its calls from one class for each area, which has a module of
  its own (`_pool.py`, `_snapshot.py`).
- What needs no handle is a function of the module rather than a call of `Zfs`,
  such as `check_pool_name` and `clear_vdev_label`.
- A call with more than one argument takes them by keyword alone, so that a
  caller cannot swap two names and a new option changes no other call.
- What `Zfs` returns is a `NamedTuple` that holds no memory of the C library, so
  that nothing in Python can outlive what it points to. None stands for NULL and
  for `RLIBZFS_NONE`. What a call takes with fields of its own is a dataclass
  (`NewVdev`).
- A listing is an iterator that closes itself at its end or when it is dropped
  (`Listing`).
- A wait for an event goes on after a signal, as those of Python's own library
  do, unless the signal's handler raises an exception (`EventCalls.events`).
- `Zfs` has no `close()`, because one thread could then close the handle while
  another uses it (`Handle.__init__`).
- An option that does nothing on Linux is left out of `Zfs`. That is the one
  that unmounts by force, since ZFS on Linux has no `umount_begin`
  (`zpl_super_operations`, `module/os/linux/zfs/zpl_super.c`).
- Text with a NUL is refused, since C would act on the part before it (`to_c`),
  and so is a number that its C type cannot hold, since ctypes would cut it
  (`unsigned`).
- The state of a vdev is an `int`, as a newer ZFS module can report one that
  `VdevState` does not have (`VdevStats.state`).
- The fields of an argument struct are set one by one, because mypy checks the
  name and the type of each, while ctypes takes any keyword for its constructor.
- `python3-truenas-rlibzfs` depends on the exact version of the C library that
  it was built with, because ctypes cannot tell that a struct has changed
  (`debian/control`).

## Kernel and ZFS

- Check every ioctl, structure and nvlist key against the ZFS that the
  product ships.
- `.github/trains.json` in the ZFS fork pairs each ZFS branch with its kernel.
  Confirm with `git log -1` that a reference tree is at that revision before
  you cite it.
- Cite kernel and ZFS behaviour by function and file. Read ZFS property
  defaults from `module/zcommon/zfs_prop.c`.
- Check a structure that the kernel copies against
  `lib/libzfs_core/libzfs_core.abi` on every train.
- Prove ioctl behaviour in the QEMU job because the other jobs have no
  `/dev/zfs`.

## Fuzzing

- Do not commit a corpus.
- Put regressions in `cargo test` beside the code.
- A target asserts a property rather than only the absence of a panic. Show
  that a new target bites.
- A target that receives runs against the fake kernel, through
  `truenas_rlibzfs`'s `__fuzz` feature, which builds the fake for it.

## Tests

- Gate a skip with a `TRUENAS_RLIBZFS_REQUIRE_*` variable that CI sets.
  - `TRUENAS_RLIBZFS_REQUIRE_ZFS_SRC` covers the checks against the ZFS tree
    in `ZFS_SRC`.
  - `TRUENAS_RLIBZFS_REQUIRE_NVORACLE`, `TRUENAS_RLIBZFS_REQUIRE_PROPORACLE`
    and `TRUENAS_RLIBZFS_REQUIRE_ZORACLE` cover the oracles that
    `TRUENAS_RLIBZFS_NVORACLE`, `TRUENAS_RLIBZFS_PROPORACLE` and
    `TRUENAS_RLIBZFS_ZORACLE` name.
  - `TRUENAS_RLIBZFS_REQUIRE_ZFS` covers the tests that need the module. The
    live tests also need `TRUENAS_RLIBZFS_TEST_POOL` to name the pools that
    `tools/fixture.sh` built. Each test that changes state does so on a
    resource or pool of its own, destroys it and lets its pool settle
    (`settle`), since frees and history lines reach the disk a txg later and
    would move the space that a later comparison with the CLI reads. It stays
    out of `resources.rs`, whose tests compare whole pools while the other
    tests of the same binary run.
  - `TRUENAS_RLIBZFS_REQUIRE_ROOT` and `TRUENAS_RLIBZFS_REQUIRE_UNPRIVILEGED`
    cover the tests of what only root may read and of what other users are
    refused.
  - `TRUENAS_RLIBZFS_REQUIRE_PYLIBZFS` covers the comparisons with
    `truenas_pylibzfs`.
  - `TRUENAS_RLIBZFS_REQUIRE_SECRETMEM` covers the tests that need
    `memfd_secret`, which a container's seccomp profile may block.
  - `TRUENAS_RLIBZFS_REQUIRE_CBINDGEN` covers the check that the C headers are
    current.
- Compare a live value that can change while the test runs with a read of the
  oracle before it and one after it (`between`).
- Build a pool layout or state that a test needs in `tools/fixture.sh`.
- A test that needs a resource or pool of its own creates and destroys it with
  the crate. `tools/fixture.sh` and the comparisons with the CLI keep the
  CLI, because they check the crate against it.
- Expected bytes come from the specification and are written out by hand.
  `tools/nvoracle` checks them against libnvpair, and `tools/zoracle` the
  inflate against zlib.
- The fake kernel can write a send's stream to the descriptor the send names,
  once its lock is released, so that a send that fills a pipe waits for a
  receive on another thread, and reads a receive's stream from the descriptor
  the receive names (`Model::streams`, `file_of`).
- The C program calls every function of `libtruenas_rlibzfs`, which its build
  checks, and works on pools of its own.
- The Python tests use pytest. The live ones cover the behaviour that the tests
  of `truenas_pylibzfs` cover, but copy nothing from them, since those are
  LGPL-3.0. Several run at the same time, each on pools that it makes on files
  (`Pools`). `test_cli.py` compares what is read with the output of `zfs` and
  `zpool`, on the pools of `tools/fixture.sh`.
- Prove that a test bites by breaking what it guards, watching it fail and
  then restoring it.
- Each added test must catch a defect that no other test catches.
- Name a test after the defect it catches instead of explaining it in a
  comment.
- A guard made of `debug_assert` and `if` needs a test for each build. The
  release test checks the effect of the `if`.
- Make a skip loud or gated when the environment hides a failure. Root is
  never denied by DAC. A container has no `/dev/zfs`.
- Do not exhaust a process-wide resource like the fd table because the tests
  in one binary share a process.

## Reviews

- External reviews run again after a merge. Fix each finding above LOW or
  answer it in the code with its reason.
- Check each finding and each proposed patch against the source.

## Commits

- Write a terse subject and wrap the body at 72 columns.
- Add no attribution trailers, tool names or model names.
- Say what changed and why it was wrong. Do not describe the review or the
  agent.
- Make one commit per logical change.
- Write commit messages and pull request descriptions in the same plain style
  as comments.

## Comments

- Write a comment only where a human reader absolutely needs it, or to
  document a public interface.
- Private items, tests and code that reads plainly carry no comments.
- Use plain words.
- Keep each thought in one complete sentence rather than breaking it into
  short sentences or fragments.
- Do not glue separate thoughts into one sentence with commas, colons or
  semicolons.
- Leave out asides and clauses that the reader does not need.
- Do not repeat what the code says. Leave out history and figures from a
  single run.
- A `// SAFETY:` comment gives only the reason that the block is sound.
- Do not name a consumer of the crate.
- Wrap code and comments at 120 columns and Markdown at 80.

## File size

- No file has more than about 1,500 lines except in extreme circumstances. A
  generated file that is in git counts too, such as a C header.
- Split a file before it grows past that, in a commit of its own that only moves
  code. Names, paths, test names and test counts stay the same.

## The gate

Run this before you report work as done, with `ZFS_SRC` set to a ZFS source
tree, such as a clone of a train's branch of `truenas/zfs`. Report each failure
with its output and name any step you skipped.

```sh
git ls-files '*.sh' | xargs shellcheck

cargo fmt --all --check
cargo fmt --all --check --manifest-path fuzz/Cargo.toml
cargo clippy --workspace -- -D warnings
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --release --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps

cargo clippy -p truenas_rlibzfs --features __fuzz --all-targets -- -D warnings
cargo clippy -p truenas_zfs_ioctl --features __fuzz,__testing --all-targets \
  -- -D warnings
cargo clippy -p truenas_zfs_ioctl --features __testing --all-targets \
  -- -D warnings

tools/nvoracle/build.sh
tools/proporacle/build.sh
tools/zoracle/build.sh
export TRUENAS_RLIBZFS_NVORACLE="$PWD/target/nvoracle" \
       TRUENAS_RLIBZFS_REQUIRE_NVORACLE=1 \
       TRUENAS_RLIBZFS_PROPORACLE="$PWD/target/proporacle" \
       TRUENAS_RLIBZFS_REQUIRE_PROPORACLE=1 \
       TRUENAS_RLIBZFS_ZORACLE="$PWD/target/zoracle" \
       TRUENAS_RLIBZFS_REQUIRE_ZORACLE=1 \
       TRUENAS_RLIBZFS_REQUIRE_ZFS_SRC=1 \
       TRUENAS_RLIBZFS_REQUIRE_CBINDGEN=1
cargo test --workspace --no-fail-fast
cargo test --workspace --release --no-fail-fast

tools/ctest/build.sh
target/ctest/ctest

(cd python && ruff check && ruff format --check && mypy)
LD_LIBRARY_PATH="$PWD/target/ctest" PYTHONPATH=python \
  python3 -m pytest python/tests

(cd fuzz && cargo +nightly fuzz build)

cargo "+$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)" \
  check --workspace --all-targets
```

- Clippy also runs without `--all-targets`, because that turns on the features
  that the tests need and so hides what a build without them leaves unused.
- Building needs the OpenSSL headers (`libssl-dev`). The oracles need a C
  compiler and the headers of libtirpc (`libtirpc-dev`) and zlib
  (`zlib1g-dev`). The check of the C headers needs
  `cargo install --locked cbindgen --version 0.29.4`, and the C program GCC with
  its sanitizers. The Python library is checked with ruff 0.16.0 and mypy 2.5.0,
  which reads the types of pytest 8.3.5.
- A change to an ioctl also runs the live tests on a ZFS host:
  `tools/vm/vm.sh setup` once, then `vm.sh start`, `vm.sh test`, `vm.sh pytest`
  and `vm.sh stop`. A change to the Python library needs only `vm.sh pytest`.
