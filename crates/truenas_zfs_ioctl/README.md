# truenas_zfs_ioctl

Sends the ioctls of `/dev/zfs` as the ZFS kernel module takes them, without
libzfs or libzfs_core.

## Scope

This crate exists only as the layer between the kernel module and a typed model
of pools and resources. It has a call for each ioctl that it supports. A call is
typed only as far as the ioctl is and returns what the kernel returns. The
defaults and sources of properties and the rules for what may be set are out of
scope.

- `ZfsDevice::open` refuses a kernel older than Linux 6.18. It also refuses any
  module other than ZFS 2.4, because the module copies its structures at the
  size of its own release. The `unsafe` `ZfsDevice::open_unchecked` takes any
  release of the module.
- A call checks nothing that the kernel does not, but it refuses a name that
  does not fit the ioctl or that has a NUL byte, at which the kernel would cut
  it.
- Fixed structures come back as Rust types and name-value lists as the `NvList`
  of `truenas_nvpair`.
- A call that can read more or less of a dataset takes a mask of the parts to
  read, as `statx` does, and the answer says which of them the dataset has.
- Datasets, snapshots, events and the records of a pool's history come one at a
  time from iterators.
- A failure in the kernel keeps its errno. Where the kernel names the items that
  failed, the error lists them with an errno for each.
- A wrapping key and the list that carries it to the kernel are kept only in
  `memfd_secret` memory. A call that needs such memory fails without it.
- The crate logs nothing to a pool's history on its own. A caller sends its line
  with `ZfsDevice::log_history`.

In `src/`, only `kernel/sys.rs`, which makes the system calls, has unsafe code.
