// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod material;

use std::fmt;

use truenas_nvpair::NvList;
use truenas_ros::secrets::Secret;
use truenas_zfs_ioctl::{ChangeKeyArgs, Errno, Ioc, KeyChange, LoadKeyArgs, ObjsetMask, ObjsetStatsArgs, WrappingKey};

use crate::error::Error;
use crate::pool::altroot::Altroot;
use crate::props::{NewValue, ZfsProp, ZfsPropSet, prop_number};
use crate::resource::list::Shared;
use crate::resource::{Resource, ResourceMask, Want};
use crate::zfs::Zfs;
use material::{MAX_PBKDF2_ITERATIONS, MIN_PBKDF2_ITERATIONS, Material, refused};

const PBKDF2_SALT: &str = "pbkdf2salt";

const KEY_PROPS: ZfsPropSet = ZfsPropSet::of(&[
    ZfsProp::Keyformat,
    ZfsProp::EncryptionRoot,
    ZfsProp::Keylocation,
    ZfsProp::Pbkdf2Iters,
    ZfsProp::Keystatus,
]);

/// How a resource is encrypted, from its properties.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncryptionInfo {
    /// The encryption root, whose wrapping key wraps the resource's keys.
    pub encryption_root: String,
    /// Whether the resource is its own encryption root.
    pub is_root: bool,
    /// The `keylocation` of an encryption root, and `None` for any other resource, as libzfs reports it.
    pub key_location: Option<String>,
    /// Whether the key is loaded (`keystatus` is `available`).
    pub key_loaded: bool,
}

impl EncryptionInfo {
    /// The properties that [`Resource::encryption`] reads.
    pub const PROPS: ZfsPropSet = ZfsPropSet::of(&[
        ZfsProp::Encryption,
        ZfsProp::EncryptionRoot,
        ZfsProp::Keylocation,
        ZfsProp::Keystatus,
    ]);
}

pub(crate) const ZIO_CRYPT_ON: u64 = 1;
pub(crate) const ZIO_CRYPT_OFF: u64 = 2;
pub(crate) const ZFS_KEYSTATUS_UNAVAILABLE: u64 = 1;
pub(crate) const ZFS_KEYSTATUS_AVAILABLE: u64 = 2;

pub(crate) fn is_off(cipher: &NewValue) -> bool {
    *cipher == NewValue::Number(ZIO_CRYPT_OFF)
}

pub(crate) fn encrypted_in(props: &NvList) -> bool {
    prop_number(props, ZfsProp::Encryption.name()).is_some_and(|crypt| crypt != ZIO_CRYPT_OFF)
}

impl Resource {
    /// How the resource is encrypted, from [`EncryptionInfo::PROPS`]. `None` when it is not, or when those properties
    /// were not asked for.
    pub fn encryption(&self) -> Option<EncryptionInfo> {
        let props = &self.props;
        if props
            .number(ZfsProp::Encryption)
            .is_none_or(|crypt| crypt == ZIO_CRYPT_OFF)
        {
            return None;
        }
        let root = props.string(ZfsProp::EncryptionRoot).filter(|root| !root.is_empty())?;
        let is_root = root == self.name;
        Some(EncryptionInfo {
            encryption_root: root.to_owned(),
            is_root,
            key_location: props
                .string(ZfsProp::Keylocation)
                .filter(|_| is_root)
                .map(str::to_owned),
            key_loaded: props.number(ZfsProp::Keystatus) == Some(ZFS_KEYSTATUS_AVAILABLE),
        })
    }
}

/// The format of a key (`keyformat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KeyFormat {
    /// 32 bytes, the wrapping key itself.
    Raw,
    /// 64 hex digits that spell the wrapping key.
    Hex,
    /// A passphrase, which PBKDF2 turns into the wrapping key.
    Passphrase,
}

impl KeyFormat {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Hex => "hex",
            Self::Passphrase => "passphrase",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        [Self::Raw, Self::Hex, Self::Passphrase]
            .into_iter()
            .find(|format| format.name() == name)
    }
}

/// Where the material of a key to load comes from.
#[derive(Clone, Copy, Debug, Default)]
pub enum KeySource<'a> {
    /// The material, in the resource's key format: 32 bytes for a raw key, 64 hex digits for a hex key, or the
    /// passphrase. Of a hex key or a passphrase only the first line counts, as libzfs reads them. A passphrase with a
    /// NUL byte is refused, wherever it comes from.
    Key(&'a Secret),
    /// A `file:///` URI of a file to read the material from, in place of the resource's `keylocation`. Of a hex key
    /// or a passphrase only the first line counts, read from at most the first 4096 bytes.
    Location(&'a str),
    /// The file that the resource's `keylocation` names, as for [`KeySource::Location`]. A `keylocation` of `prompt`
    /// is refused, since nothing can be asked.
    #[default]
    KeyLocationProperty,
}

/// Where the material of a new key comes from.
#[derive(Clone, Copy, Debug)]
pub enum NewKeySource<'a> {
    /// The material, as for [`KeySource::Key`]. The resource's `keylocation` becomes `prompt`.
    Key(&'a Secret),
    /// A `file:///` URI of a file to read the material from, as for [`KeySource::Location`]. It becomes the
    /// resource's `keylocation`.
    Location(&'a str),
}

/// The key of a new encryption root, which [`CreateResourceArgs::encryption`](crate::CreateResourceArgs::encryption)
/// gives.
#[derive(Clone, Copy, Debug)]
pub struct NewEncryption<'a> {
    /// The format of the key.
    pub format: KeyFormat,
    /// Where the key comes from.
    pub key: NewKeySource<'a>,
    /// How many PBKDF2 iterations turn a passphrase into the wrapping key, from
    /// [`NewEncryption::MIN_PBKDF2_ITERATIONS`] to [`NewEncryption::MAX_PBKDF2_ITERATIONS`]. A raw or hex key
    /// ignores it.
    pub pbkdf2_iterations: u64,
}

impl<'a> NewEncryption<'a> {
    /// The fewest PBKDF2 iterations a new passphrase takes, which [`NewEncryption::new`] sets. It is
    /// truenas_pylibzfs's minimum (`PBKDF2_MIN_ITERS`, `src/libzfs/py_zfs_crypto.c`), well above the 350,000 libzfs
    /// uses by default.
    pub const MIN_PBKDF2_ITERATIONS: u64 = MIN_PBKDF2_ITERATIONS;
    /// The most PBKDF2 iterations a new passphrase may have: `i32::MAX`, since libzfs cuts them to a C `int`.
    pub const MAX_PBKDF2_ITERATIONS: u64 = MAX_PBKDF2_ITERATIONS;

    /// A key with [`NewEncryption::MIN_PBKDF2_ITERATIONS`] for a passphrase.
    pub fn new(format: KeyFormat, key: NewKeySource<'a>) -> Self {
        Self {
            format,
            key,
            pbkdf2_iterations: MIN_PBKDF2_ITERATIONS,
        }
    }
}

pub(crate) struct NewKey<'a> {
    pub(crate) key: WrappingKey,
    pub(crate) props: NvList,
    pub(crate) location: &'a str,
}

/// Checks a new key and makes its wrapping key as libzfs makes it (`populate_create_encryption_params_nvlists`,
/// `lib/libzfs/libzfs_crypto.c`).
pub(crate) fn new_key<'a>(resource: &str, new: &NewEncryption<'a>) -> Result<NewKey<'a>, Error> {
    let passphrase = new.format == KeyFormat::Passphrase;
    if passphrase && new.pbkdf2_iterations < MIN_PBKDF2_ITERATIONS {
        return Err(refused(resource, KeyRefusal::TooFewIterations));
    }
    if passphrase && new.pbkdf2_iterations > MAX_PBKDF2_ITERATIONS {
        return Err(refused(resource, KeyRefusal::TooManyIterations));
    }
    let (material, location) = match new.key {
        NewKeySource::Key(secret) => (Material::Given(secret.as_bytes()), "prompt"),
        NewKeySource::Location(location) => (material::read(resource, location, new.format)?, location),
    };
    let (salt, iterations) = if passphrase {
        (material::new_salt()?, new.pbkdf2_iterations)
    } else {
        (0, 0)
    };
    let key = material::derive(resource, new.format, material.key(new.format), salt, iterations, true)?;
    let format = ZfsProp::Keyformat
        .desc()
        .index_value(new.format.name())
        .expect("the key formats of the property table");
    let mut props = NvList::new();
    props.push(ZfsProp::Keyformat.name(), format).expect("a short name");
    props
        .push_string(ZfsProp::Keylocation.name(), location)
        .map_err(|_| refused(resource, KeyRefusal::UnsupportedLocation(location.to_owned())))?;
    if passphrase {
        props.push(PBKDF2_SALT, salt).expect("a short name");
        props
            .push(ZfsProp::Pbkdf2Iters.name(), iterations)
            .expect("a short name");
    }
    Ok(NewKey { key, props, location })
}

/// What [`Zfs::load_encryption_key`] and [`Zfs::check_encryption_key`] load.
#[derive(Clone, Copy, Debug, Default)]
pub struct LoadEncryptionKeyArgs<'a> {
    /// The encryption root.
    pub resource: &'a str,
    /// Where its key comes from.
    pub key: KeySource<'a>,
}

/// What [`Zfs::change_encryption_key`] changes.
#[derive(Clone, Copy, Debug)]
pub struct ChangeEncryptionKeyArgs<'a> {
    /// The encrypted resource, which becomes an encryption root if it is not one.
    pub resource: &'a str,
    /// The new key.
    pub encryption: NewEncryption<'a>,
}

impl<'a> ChangeEncryptionKeyArgs<'a> {
    /// A change to a new key, with [`NewEncryption::MIN_PBKDF2_ITERATIONS`] for a passphrase.
    pub fn new(resource: &'a str, format: KeyFormat, key: NewKeySource<'a>) -> Self {
        Self {
            resource,
            encryption: NewEncryption::new(format, key),
        }
    }
}

/// Why a key is not loaded or changed as asked.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum KeyRefusal {
    /// The resource is not encrypted.
    NotEncrypted,
    /// The resource is not an encryption root, so its key is the named encryption root's.
    NotEncryptionRoot(String),
    /// The resource's `keylocation` is `prompt`, and no key was given.
    NoKeyGiven,
    /// The key is loaded already. [`Error::errno`] returns `EEXIST` for it, as the kernel does.
    KeyLoaded,
    /// The location is not a `file:///` URI, the only kind that is read.
    UnsupportedLocation(String),
    /// The raw key is not 32 bytes long.
    RawKeyLength,
    /// The hex key is not 64 hex digits.
    BadHexKey,
    /// The new passphrase is not 8 to 512 bytes long.
    PassphraseLength,
    /// The passphrase holds a NUL byte. libzfs measures a passphrase up to its first NUL (`derive_key`,
    /// `lib/libzfs/libzfs_crypto.c`), so it would derive the key from fewer bytes than were given.
    NulInPassphrase,
    /// The new passphrase has fewer PBKDF2 iterations than [`NewEncryption::MIN_PBKDF2_ITERATIONS`].
    TooFewIterations,
    /// The new passphrase has more PBKDF2 iterations than [`NewEncryption::MAX_PBKDF2_ITERATIONS`], the most
    /// a C `int` holds. libzfs passes them to OpenSSL as one (`derive_key`, `lib/libzfs/libzfs_crypto.c`), so it would
    /// derive the key with fewer.
    TooManyIterations,
    /// The PBKDF2 iterations of a passphrase, cut to the C `int` that libzfs passes them to OpenSSL as, are fewer than
    /// one, so libzfs could derive no key with them either (`derive_key`, `lib/libzfs/libzfs_crypto.c`).
    UnusableIterations(u64),
    /// The resource is the root dataset of its pool, which has no parent to inherit a key from. libzfs refuses it too
    /// (`zfs_crypto_rewrap`, `lib/libzfs/libzfs_crypto.c`), and the kernel does not check for it, see
    /// [`ZfsDevice::change_key`](truenas_zfs_ioctl::ZfsDevice::change_key).
    RootDataset,
}

impl KeyRefusal {
    pub(crate) fn errno(&self) -> Option<Errno> {
        match self {
            Self::KeyLoaded => Some(Errno::EEXIST),
            _ => None,
        }
    }
}

impl fmt::Display for KeyRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotEncrypted => f.write_str("is not encrypted"),
            Self::NotEncryptionRoot(root) => write!(f, "takes its key from the encryption root {root:?}"),
            Self::NoKeyGiven => f.write_str("has keylocation=prompt, so its key must be given"),
            Self::KeyLoaded => f.write_str("has its key loaded already"),
            Self::UnsupportedLocation(location) => {
                write!(
                    f,
                    "cannot read a key from {location:?}, since only file:/// locations are read"
                )
            }
            Self::RawKeyLength => f.write_str("takes a raw key of exactly 32 bytes"),
            Self::BadHexKey => f.write_str("takes a hex key of exactly 64 hex digits"),
            Self::PassphraseLength => f.write_str("takes a new passphrase of 8 to 512 bytes"),
            Self::NulInPassphrase => f.write_str("takes no passphrase that holds a NUL byte"),
            Self::TooFewIterations => write!(
                f,
                "takes a new passphrase with at least {MIN_PBKDF2_ITERATIONS} PBKDF2 iterations"
            ),
            Self::TooManyIterations => write!(
                f,
                "takes a new passphrase with at most {MAX_PBKDF2_ITERATIONS} PBKDF2 iterations"
            ),
            Self::UnusableIterations(iterations) => write!(
                f,
                "takes no passphrase with {iterations} PBKDF2 iterations, which libzfs cuts to {} as a C int",
                *iterations as i32
            ),
            Self::RootDataset => {
                f.write_str("is the root dataset of its pool, which has no parent to inherit a key from")
            }
        }
    }
}

impl Zfs {
    /// Loads the key of an encryption root, as `zfs load-key` does (`ZFS_IOC_LOAD_KEY`). The wrapping key is made
    /// from the material with the resource's `keyformat`, `pbkdf2salt` and `pbkdf2iters` as libzfs makes it, and it is
    /// held only in `memfd_secret` memory, as is material read from a file. A loaded key mounts nothing. A key that is
    /// loaded already is refused before any material is read or any key made, as `zfs_crypto_load_key` refuses it.
    ///
    /// # Errors
    ///
    /// [`Error::KeyRefused`] before any key is sent, with [`KeyRefusal::KeyLoaded`] when the key is loaded already.
    /// [`Error::KeyFile`] when the key file cannot be read, and [`Error::SecretMemory`] when no `memfd_secret` memory
    /// can be had. [`Error::Ioctl`] with `EACCES` for the wrong key, `EEXIST` when the key was loaded after it was
    /// read, and `EPERM` without the permission to load it.
    pub fn load_encryption_key(&self, args: &LoadEncryptionKeyArgs<'_>) -> Result<(), Error> {
        let key = self.wrapping_key(args, true)?;
        self.device().load_key(&LoadKeyArgs {
            name: args.resource,
            key: &key,
            verify_only: false,
        })?;
        Ok(())
    }

    /// Whether a key is that of an encryption root, which the kernel checks without loading it, as
    /// `zfs load-key -n` does. It is made as for [`Zfs::load_encryption_key`]. Material that cannot be a key of the
    /// resource's `keyformat`, a raw key that is not 32 bytes, a hex key that is not 64 hex digits, or a passphrase
    /// with a NUL byte, is not the key, which truenas_pylibzfs's `check_key` answers too.
    ///
    /// # Errors
    ///
    /// Those of [`Zfs::load_encryption_key`], but for the wrong key, which is `false`, and for material that cannot be
    /// a key, refused with [`KeyRefusal::RawKeyLength`], [`KeyRefusal::BadHexKey`] or [`KeyRefusal::NulInPassphrase`]
    /// there, which is `false` too.
    pub fn check_encryption_key(&self, args: &LoadEncryptionKeyArgs<'_>) -> Result<bool, Error> {
        let key = match self.wrapping_key(args, false) {
            Ok(key) => key,
            Err(Error::KeyRefused {
                reason: KeyRefusal::RawKeyLength | KeyRefusal::BadHexKey | KeyRefusal::NulInPassphrase,
                ..
            }) => return Ok(false),
            Err(e) => return Err(e),
        };
        match self.device().load_key(&LoadKeyArgs {
            name: args.resource,
            key: &key,
            verify_only: true,
        }) {
            Ok(()) => Ok(true),
            Err(e) if e.errno() == Some(Errno::EACCES) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Unloads the key of an encryption root, as `zfs unload-key` does (`ZFS_IOC_UNLOAD_KEY`). Its resources must be
    /// unmounted first, since this unmounts nothing.
    ///
    /// # Errors
    ///
    /// [`Error::Ioctl`] with `EACCES` when the resource has no loaded key of its own, which is so for a resource that
    /// is not an encryption root (`spa_keystore_unload_wkey_impl`, `module/zfs/dsl_crypt.c`), `EBUSY` while a resource
    /// that needs the key is mounted or open, and `EPERM` without the permission.
    pub fn unload_encryption_key(&self, resource: &str) -> Result<(), Error> {
        Ok(self.device().unload_key(resource)?)
    }

    /// Wraps the keys of an encrypted resource with a new key, as `zfs change-key` does (`ZFS_IOC_CHANGE_KEY`), which
    /// makes it an encryption root if it is not one. A new passphrase gets a fresh salt from OpenSSL's random bytes.
    /// The new wrapping key is made as libzfs makes it and is held only in `memfd_secret` memory. Then it logs
    /// `zfs change-key <resource> keylocation=<location>, keyformat=<format>` to the pool's history.
    ///
    /// # Errors
    ///
    /// [`Error::KeyRefused`] before any key is sent, and [`Error::KeyFile`] and [`Error::SecretMemory`] as for
    /// [`Zfs::load_encryption_key`]. [`Error::Ioctl`] with `EACCES` when the resource's key is not loaded, `EINVAL`
    /// for a clone or a resource that is not encrypted, and `EPERM` without the permission.
    /// [`Error::HistoryNotLogged`] when the key was changed but the history line could not be logged.
    pub fn change_encryption_key(&self, args: &ChangeEncryptionKeyArgs<'_>) -> Result<(), Error> {
        let new = new_key(args.resource, &args.encryption)?;
        self.device().change_key(&ChangeKeyArgs {
            name: args.resource,
            change: KeyChange::NewKey {
                props: &new.props,
                key: &new.key,
            },
        })?;
        self.log(|| {
            format!(
                "zfs change-key {} keylocation={}, keyformat={}",
                args.resource,
                new.location,
                args.encryption.format.name()
            )
        })
    }

    /// Wraps the keys of an encryption root with its parent's key, as `zfs change-key -i` does
    /// (`ZFS_IOC_CHANGE_KEY`), so that it stops being an encryption root. Then it logs `zfs change-key -i <resource>`
    /// to the pool's history.
    ///
    /// # Errors
    ///
    /// [`Error::KeyRefused`] with [`KeyRefusal::RootDataset`] for the root dataset of a pool, before anything is sent.
    /// [`Error::Ioctl`] with `EACCES` when a key it needs is not loaded, `EINVAL` for a resource that is not an
    /// encryption root or whose parent is not encrypted, and `EPERM` without the permission.
    /// [`Error::HistoryNotLogged`] when the key was changed but the history line could not be logged.
    pub fn inherit_encryption_key(&self, resource: &str) -> Result<(), Error> {
        if !resource.is_empty() && !resource.contains(['/', '@', '#', '%']) {
            return Err(refused(resource, KeyRefusal::RootDataset));
        }
        self.device().change_key(&ChangeKeyArgs {
            name: resource,
            change: KeyChange::Inherit,
        })?;
        self.log(|| format!("zfs change-key -i {resource}"))
    }

    fn wrapping_key(&self, args: &LoadEncryptionKeyArgs<'_>, unloaded: bool) -> Result<WrappingKey, Error> {
        let objset = self.device().objset_stats(&ObjsetStatsArgs {
            name: args.resource,
            want: ObjsetMask::PROPS,
        })?;
        let salt = objset
            .props
            .as_ref()
            .and_then(|list| prop_number(list, PBKDF2_SALT))
            .unwrap_or(0);
        let want = Want {
            props: KEY_PROPS,
            mask: ResourceMask::empty(),
        };
        let resource = Shared::new(self, Altroot::Cached).resource(Ioc::ObjsetStats, objset, &want)?;
        let props = resource.props();
        let Some(format) = props.string(ZfsProp::Keyformat).and_then(KeyFormat::from_name) else {
            return Err(refused(args.resource, KeyRefusal::NotEncrypted));
        };
        match props.string(ZfsProp::EncryptionRoot) {
            Some(root) if root == args.resource => {}
            Some(root) => return Err(refused(args.resource, KeyRefusal::NotEncryptionRoot(root.to_owned()))),
            None => return Err(refused(args.resource, KeyRefusal::NotEncrypted)),
        }
        if unloaded && props.number(ZfsProp::Keystatus) == Some(ZFS_KEYSTATUS_AVAILABLE) {
            return Err(refused(args.resource, KeyRefusal::KeyLoaded));
        }
        let material = match args.key {
            KeySource::Key(secret) => Material::Given(secret.as_bytes()),
            KeySource::Location(location) => material::read(args.resource, location, format)?,
            KeySource::KeyLocationProperty => match props.string(ZfsProp::Keylocation) {
                Some("prompt") | None => return Err(refused(args.resource, KeyRefusal::NoKeyGiven)),
                Some(location) => material::read(args.resource, location, format)?,
            },
        };
        material::derive(
            args.resource,
            format,
            material.key(format),
            salt,
            props.number(ZfsProp::Pbkdf2Iters).unwrap_or(0),
            false,
        )
    }
}

#[cfg(test)]
mod tests;
