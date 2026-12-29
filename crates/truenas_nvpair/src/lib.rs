// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Name-value lists in the binary layouts that libnvpair and the ZFS kernel module pack them in.
//!
//! The ZFS ioctls pass arguments and results as packed `nvlist_t`s. The kernel packs every result with
//! `NV_ENCODE_NATIVE` and accepts native input, so this crate implements that encoding in both directions. It also
//! packs and unpacks `NV_ENCODE_XDR`, which the header of a replication stream ([`NvList::pack_xdr`]), the labels of
//! devices and the cache file are written in. The native layout and the rules it enforces follow
//! `module/nvpair/nvpair.c`:
//!
//! - A pair's size must be exactly its header, its name and its value, each part padded to 8 bytes.
//! - Names are non-empty when terminated and hold no NUL. Strings are NUL-terminated within their pair.
//! - A `boolean_t` is 0 or 1. A scalar has one element and a [`DataType::Boolean`] has none.
//! - Embedded lists have version 0 and keep only the two unique-name flags.
//!
//! The crate is the step between those bytes and typed structs. It is not a general-purpose nvlist library. A
//! lookup scans the list, so code that reads a list walks it once and fills a struct. Code that builds a list from a
//! struct appends each field with [`NvList::push`], which does not look for the name first.
//!
//! ```
//! use truenas_nvpair::{NvList, NvValue};
//!
//! struct Pool {
//!     guid: u64,
//!     name: String,
//! }
//!
//! let mut config = NvList::new();
//! config.push("pool_guid", 0x1234_u64)?;
//! config.push_string("name", "tank")?;
//! let bytes = config.pack_native()?;
//!
//! let mut pool = Pool { guid: 0, name: String::new() };
//! for pair in &NvList::unpack(&bytes)? {
//!     match (pair.name().to_bytes(), pair.value()) {
//!         (b"pool_guid", NvValue::Uint64(guid)) => pool.guid = *guid,
//!         (b"name", NvValue::String(name)) => pool.name = name.to_str()?.to_owned(),
//!         _ => {}
//!     }
//! }
//! assert_eq!((pool.guid, pool.name.as_str()), (0x1234, "tank"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
#![forbid(unsafe_code)]

mod error;
mod list;
mod native;
mod value;
mod xdr;

pub use error::{AddError, DecodeError, EncodeError, LookupError, LookupErrorKind};
pub use list::{FromNvValue, MAX_NAME_LEN, NvFlags, NvList, NvPair};
pub use native::{DECODE_MAX_DEPTH, Endian, KERNEL_MAX_DEPTH};
pub use value::{CStrings, DataType, NvValue};
