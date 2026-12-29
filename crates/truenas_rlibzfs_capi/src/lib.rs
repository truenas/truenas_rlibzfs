// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! The C library of [`truenas_rlibzfs`], which programs load as `libtruenas_rlibzfs.so.1` and call through
//! `include/truenas_rlibzfs.h`.
//!
//! A call has the name, the arguments and the fields of its counterpart in Rust. The rules that they all keep open the
//! header, and are its contract for the functions here, which are `unsafe` for that reason alone. cbindgen makes the
//! header's parts from this source, so the documentation of the items here is written for C.

#![allow(non_camel_case_types, reason = "the types have the names that C has for them")]
#![allow(unsafe_code, reason = "C passes pointers")]
#![allow(
    clippy::missing_safety_doc,
    reason = "the header's rules are the contract of every function"
)]

pub mod block;
pub mod call;
pub mod change;
pub mod error;
pub mod events;
pub mod give;
pub mod handle;
pub mod key;
pub mod mount;
pub mod pool;
pub mod props;
pub mod replication;
pub mod resource;
pub mod snapshot;
pub mod tables;
pub mod userspace;
pub mod vdev;

mod listing;
mod take;
#[cfg(test)]
mod testing;

/// The version of the library's ABI, which its file name ends with. It rises with a change that a program built with an
/// older header would not survive.
pub const RLIBZFS_ABI_VERSION: u32 = 1;

/// A number that is absent.
pub const RLIBZFS_NONE: u64 = u64::MAX;
