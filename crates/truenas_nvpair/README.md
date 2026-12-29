# truenas_nvpair

Packs and unpacks the name-value lists that the ZFS ioctls carry, in the native
binary layout of libnvpair and the ZFS kernel module, and in XDR.

## Scope

This crate exists only as the layer between those bytes and the typed structs
of `truenas_rlibzfs`. It packs the lists that the ioctls take, and it unpacks
the lists they return for `truenas_rlibzfs` to map into structs. It is not a
general-purpose nvlist library like libnvpair. Code that uses it does not work
the way libzfs does, which keeps the lists it receives and looks names up in
them one at a time.

- An `NvList` is a plain vector of pairs. It keeps every pair of a stream in
  order, so a list packs back to the bytes it came from.
- A lookup scans the list. Code that reads a list walks it once and fills a
  struct.
- Code that builds a list from a struct appends each pair with `push`, which
  does not look for the name first, because the fields of a struct and the
  keys of a map are distinct already. `add` keeps the libnvpair rule of
  replacing a pair with the same name, and scans the list to do it.
- A list with no size limit, such as the bookmarks of a dataset, the holds on a
  snapshot or the user properties, becomes a std map in the typed layer rather
  than here.
- The ioctls use the native encoding, because the kernel packs every result
  natively and accepts native input. XDR is there for replication, since libzfs
  writes the header of a `zfs send -R` stream in it, and for the labels of
  devices and the cache file, which ZFS writes in it. A list packs to the XDR
  bytes that libnvpair packs on the same machine, and an XDR stream is read as
  leniently as libnvpair reads it.

An index for fast lookups in long lists, and other features for general use,
are out of scope.
