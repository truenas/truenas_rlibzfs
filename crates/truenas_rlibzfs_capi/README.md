# truenas_rlibzfs_capi

Builds `libtruenas_rlibzfs`, the shared library through which C programs call
`truenas_rlibzfs`.

## Scope

This crate only translates between C and Rust. A call has the name, the
arguments and the fields of its counterpart in Rust, and its name starts with
`rlibzfs_`.

- A program includes `truenas_rlibzfs.h` alone, which opens with the rules that
  every call keeps.
- A call that fails returns NULL or -1 and sets `errno`, and
  `rlibzfs_last_error()` says why.
- A result is freed whole with `rlibzfs_free()`. A listing works like
  `opendir()`, `readdir()` and `closedir()`.
- A key goes from the program's memory straight into `memfd_secret` memory. The
  program has to wipe its own copy.
- A panic in the library fails the call with `EIO` and does not reach the
  program.
- A field or variant that `truenas_rlibzfs` gains fails the build of this crate
  until it has a form in C.

Only a shared library is built, so a Rust program uses `truenas_rlibzfs` itself.

## Building

```sh
cargo build --release -p truenas_rlibzfs_capi
```

builds `target/release/libtruenas_rlibzfs_capi.so`. Its SONAME is
`libtruenas_rlibzfs.so.1`, the name to install it under. The packages in
`debian/` install it with the headers and a file for `pkg-config`.

The number in the SONAME is `RLIBZFS_ABI_VERSION`. The ABI is not frozen until a
program outside this repo uses the library. After that, each incompatible change
raises the number.

## Headers

`include/truenas_rlibzfs.h` is written by hand. cbindgen makes the headers that
it includes from the source, and they are committed. `tests/header.rs` fails
when one of them is old. With cbindgen 0.29.4 installed, this writes them again.

```sh
TRUENAS_RLIBZFS_WRITE_HEADERS=1 cargo test -p truenas_rlibzfs_capi --test header
```

The declarations of the Python library are made from the headers, so write them
again too.

```sh
python3 python/mkabi.py
```
