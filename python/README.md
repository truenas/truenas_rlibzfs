# truenas_rlibzfs for Python

Calls the C library `libtruenas_rlibzfs` through ctypes. It needs Python 3.12 or
later and uses only the standard library.

## Scope

- `Zfs` has the calls that most programs need. They read, create, change and
  destroy filesystems, volumes, snapshots and pools, and mount them, load their
  keys and set the quotas of users. They import and export pools, change their
  devices, scrub and trim them, tell which features they can have, and read
  their history and the kernel's events. They also send, receive and replicate.
- `clear_vdev_label()` makes a device forget the pool that it was in.
- `abi` has every function, struct and enum of the C library. A program calls
  what `Zfs` does not have, such as bookmarks, through `abi.load()`, and keeps
  the rules that open `truenas_rlibzfs.h`.
- Names are those of the C library.
- A call with more than one argument takes them by keyword.
- Everything has a docstring and types that `mypy --strict` accepts.

```python
from truenas_rlibzfs import NewVdev, VdevLayout, Zfs

zfs = Zfs()
mirror = NewVdev(layout=VdevLayout.MIRROR, devices=["/dev/sda", "/dev/sdb"])
zfs.create_pool(name="tank", storage=[mirror], props={"ashift": 12}, mount=True)
zfs.create_resource(name="tank/data", props={"compression": "zstd"}, mount=True)
for resource in zfs.walk_resources(root="tank", props=["used"]):
    print(resource.name, resource.props["used"].number)
```

Results are `NamedTuple`s, which hold no memory of the C library, with None for
what is absent. A call that fails raises `ZfsError`, an `OSError` that also has
the code of the reason, the area that it is in and each item that failed.

## Declarations

`mkabi.py` makes the modules of `truenas_rlibzfs/abi/` from the C headers, whose
comments become the docstrings, and they are committed. `tests/test_abi.py`
fails when one of them is old. This writes them again.

```sh
python3 python/mkabi.py
```

## Testing

```sh
tools/ctest/build.sh
LD_LIBRARY_PATH="$PWD/target/ctest" PYTHONPATH=python \
  python3 -m pytest python/tests
```

runs the tests with a new build of the C library. The live tests in
`tests/live/` need root and ZFS. They make pools on files, and skip unless
`TRUENAS_RLIBZFS_TEST_POOL` names the pools that `tools/fixture.sh` built.
`tools/vm/vm.sh pytest` runs them in a VM.
