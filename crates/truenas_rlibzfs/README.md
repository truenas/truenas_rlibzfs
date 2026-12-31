# truenas_rlibzfs

Reads and changes ZFS pools and resources as `zpool` and `zfs` do, through the
ioctls of `/dev/zfs` and without libzfs.

## Scope

The kernel returns the values that are stored and leaves the rest to its
callers. This crate adds what `zpool` and `zfs` show beside them, such as the
defaults and sources of properties and the status of a pool. It checks a change
as libzfs does before it sends it. The [README of the repo](../../README.md)
lists what the crate reads, changes and replicates, and what it does not do.

- `Zfs` is a handle on the kernel module that threads can share. Each task has
  one method, such as `walk_resources`, `create_resource` or `receive`, which
  sends all the ioctls that the task needs.
- A read takes the set of properties that the caller wants and sends only the
  ioctls that the set needs.
- A listing is an iterator of results.
- A refusal by the crate has a typed reason, and a failure in the kernel keeps
  its errno.
- A call that changes a pool or resource logs one line to the pool's history.
  `Zfs::open_with` sets how the line starts or turns it off.
- Key material and wrapping keys stay in `memfd_secret` memory. A call that
  needs such memory fails without it.
- What is mounted comes from `listmount` and `statmount` rather than from
  procfs. Filesystems are mounted through the kernel's mount API rather than
  with a helper program.
- Names follow `truenas_pylibzfs`. A resource is a filesystem, volume or
  snapshot.

`examples/` has three programs that print what the crate returns in the form of
`zfs list`, `zpool status` and `zpool events`.

The crate links OpenSSL's libcrypto for random bytes and SHA-1, so building it
needs `libssl-dev`.
