// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! The keys of encrypted resources.

use std::ffi::{c_char, c_int, c_void};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{
    ChangeEncryptionKeyArgs, Errno, Error, KeyFormat, KeySource, LoadEncryptionKeyArgs, NewEncryption, NewKeySource,
    Secret,
};

use crate::call::{Fail, answer, status};
use crate::handle::{library, rlibzfs};
use crate::take::{self, Take, arg, choice, items, required};

/// The format of a key.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_key_format {
    /// 32 bytes of any value.
    RLIBZFS_KEY_FORMAT_RAW = 1,
    /// 64 hex digits.
    RLIBZFS_KEY_FORMAT_HEX = 2,
    /// A passphrase, which is 8 to 512 bytes long.
    RLIBZFS_KEY_FORMAT_PASSPHRASE = 3,
}

choice!(KeyFormat => rlibzfs_key_format {
    Raw: RLIBZFS_KEY_FORMAT_RAW,
    Hex: RLIBZFS_KEY_FORMAT_HEX,
    Passphrase: RLIBZFS_KEY_FORMAT_PASSPHRASE,
});

enum Given<'a> {
    Key(Secret),
    Location(&'a str),
}

/// The key that C gives, or the file that it is in. A key goes from the memory of C straight into `memfd_secret`
/// memory.
///
/// # Safety
///
/// `key` is NULL or points to `key_size` bytes, and `location` is NULL or points to a string.
unsafe fn given<'a>(key: *const c_void, key_size: usize, location: *const c_char) -> Result<Option<Given<'a>>, Fail> {
    // SAFETY: as the caller says.
    let (location, key) = unsafe {
        let location: Option<&'a str> = arg!(location);
        let bytes = items(key.cast::<u8>(), key_size).map_err(|fail| fail.at("key"))?;
        (location, (!key.is_null()).then_some(bytes))
    };
    match (key, location) {
        (Some(_), Some(_)) => Err(Fail::argument("is given as well as a key").at("location")),
        (Some(key), None) => match Secret::new(key) {
            Ok(secret) => Ok(Some(Given::Key(secret))),
            Err(errno) => Err(Error::SecretMemory(Errno(errno as i32)).into()),
        },
        (None, location) => Ok(location.map(Given::Location)),
    }
}

/// A new key, which is either in `key` or in the file at `location`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_new_encryption {
    /// The format of the key. It has to be given.
    pub format: MaybeUninit<rlibzfs_key_format>,
    /// The key, or NULL. The library copies it only into memory from `memfd_secret()`. The program wipes its own copy.
    pub key: *const c_void,
    /// The size of `key` in bytes.
    pub key_size: usize,
    /// The `file:///` URI of the file, or NULL. It becomes the `keylocation`, which is `prompt` for a key in `key`.
    pub location: *const c_char,
    /// How many PBKDF2 iterations turn a passphrase into the wrapping key, or 0 for 1300000, which is the least that is
    /// allowed.
    pub pbkdf2_iterations: u64,
}

const _: () = assert!(NewEncryption::MIN_PBKDF2_ITERATIONS == 1_300_000);

/// A new key that C gives, for as long as the library uses it.
pub(crate) struct NewKey<'a> {
    format: KeyFormat,
    key: Given<'a>,
    pbkdf2_iterations: u64,
}

impl<'a> Take<NewKey<'a>> for rlibzfs_new_encryption {
    unsafe fn take(self) -> Result<NewKey<'a>, Fail> {
        let Self {
            format,
            key,
            key_size,
            location,
            pbkdf2_iterations,
        } = self;
        // SAFETY: as the caller says.
        unsafe {
            Ok(NewKey {
                format: arg!(format),
                key: required(given(key, key_size, location)?).map_err(|fail| fail.at("key"))?,
                pbkdf2_iterations,
            })
        }
    }
}

impl<'a> Take<Option<NewKey<'a>>> for *const rlibzfs_new_encryption {
    unsafe fn take(self) -> Result<Option<NewKey<'a>>, Fail> {
        // SAFETY: as the caller says.
        unsafe { self.as_ref().map(|given| given.take()).transpose() }
    }
}

impl NewKey<'_> {
    pub(crate) fn encryption(&self) -> NewEncryption<'_> {
        let key = match &self.key {
            Given::Key(secret) => NewKeySource::Key(secret),
            Given::Location(location) => NewKeySource::Location(location),
        };
        let mut encryption = NewEncryption::new(self.format, key);
        if self.pbkdf2_iterations != 0 {
            encryption.pbkdf2_iterations = self.pbkdf2_iterations;
        }
        encryption
    }
}

/// The key that `rlibzfs_load_encryption_key()` loads and `rlibzfs_check_encryption_key()` checks. It is in `key`, in
/// the file at `location`, or, when neither is given, in the file that the `keylocation` of the resource names.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_load_encryption_key_args {
    /// The encryption root. It has to be given.
    pub resource: *const c_char,
    /// The key in the `keyformat` of the resource, or NULL. The library copies it only into memory from
    /// `memfd_secret()`. The program wipes its own copy.
    pub key: *const c_void,
    /// The size of `key` in bytes.
    pub key_size: usize,
    /// The `file:///` URI of the file, or NULL.
    pub location: *const c_char,
}

unsafe fn load<T>(
    args: *const rlibzfs_load_encryption_key_args,
    call: impl FnOnce(&LoadEncryptionKeyArgs<'_>) -> Result<T, Error>,
) -> Result<T, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_load_encryption_key_args {
            resource,
            key,
            key_size,
            location,
        } = take::args(args);
        let given = given(key, key_size, location)?;
        Ok(call(&LoadEncryptionKeyArgs {
            resource: arg!(resource),
            key: match &given {
                Some(Given::Key(secret)) => KeySource::Key(secret),
                Some(Given::Location(location)) => KeySource::Location(location),
                None => KeySource::KeyLocationProperty,
            },
        })?)
    }
}

/// Loads the key of an encryption root, as `zfs load-key` does. It mounts nothing. A wrong key fails with `EACCES`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_load_encryption_key(
    zfs: *const rlibzfs,
    args: *const rlibzfs_load_encryption_key_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let zfs = library(zfs)?;
        load(args, |args| zfs.load_encryption_key(args))
    })
}

/// Whether a key is that of an encryption root, without loading it. What cannot be a key in the `keyformat` of the
/// resource is not its key either.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_check_encryption_key(
    zfs: *const rlibzfs,
    args: *const rlibzfs_load_encryption_key_args,
    is_key: *mut bool,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        answer(is_key, || {
            let zfs = library(zfs)?;
            load(args, |args| zfs.check_encryption_key(args))
        })
    }
}

/// Unloads the key of an encryption root, as `zfs unload-key` does. It fails with `EBUSY` while a resource that needs
/// the key is mounted or open.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_unload_encryption_key(zfs: *const rlibzfs, resource: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.unload_encryption_key(arg!(resource))?) })
}

/// What `rlibzfs_change_encryption_key()` changes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_change_encryption_key_args {
    /// The encrypted resource. It has to be given.
    pub resource: *const c_char,
    /// The new key.
    pub encryption: rlibzfs_new_encryption,
}

/// Changes the key of an encrypted resource, as `zfs change-key` does. The key that it has now has to be loaded. A
/// resource that used the key of its parent becomes an encryption root.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_change_encryption_key(
    zfs: *const rlibzfs,
    args: *const rlibzfs_change_encryption_key_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let rlibzfs_change_encryption_key_args { resource, encryption } = take::args(args);
        let key: NewKey<'_> = arg!(encryption);
        Ok(library(zfs)?.change_encryption_key(&ChangeEncryptionKeyArgs {
            resource: arg!(resource),
            encryption: key.encryption(),
        })?)
    })
}

/// Makes an encryption root use the key of its parent, as `zfs change-key -i` does. Both keys have to be loaded.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_inherit_encryption_key(zfs: *const rlibzfs, resource: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.inherit_encryption_key(arg!(resource))?) })
}

#[cfg(test)]
mod tests;
