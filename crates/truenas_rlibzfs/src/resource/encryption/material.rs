// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fs::File;
use std::io::{self, Read};
use std::path::PathBuf;

use truenas_ros::AT_FDCWD;
use truenas_ros::secrets::SecretMem;
use truenas_ros::sync_fs::{OFlag, OpenHow, openat2};
use truenas_zfs_ioctl::WrappingKey;

use super::{KeyFormat, KeyRefusal};
use crate::error::Error;

pub(crate) const MIN_PBKDF2_ITERATIONS: u64 = 1_300_000;
pub(crate) const MAX_PBKDF2_ITERATIONS: u64 = i32::MAX as u64;
const MIN_PASSPHRASE_LEN: usize = 8;
const MAX_PASSPHRASE_LEN: usize = 512;
pub(crate) const KEY_FILE_LIMIT: usize = 4096;

mod pbkdf2;

pub(crate) enum Material<'a> {
    Given(&'a [u8]),
    Read(SecretMem, usize),
}

impl Material<'_> {
    /// The bytes that libzfs takes as the key (`get_key_material_raw`, `lib/libzfs/libzfs_crypto.c`).
    pub(crate) fn key(&self, format: KeyFormat) -> &[u8] {
        let bytes = match self {
            Self::Given(bytes) => bytes,
            Self::Read(mem, len) => &mem.as_slice()[..*len],
        };
        match format {
            KeyFormat::Raw => bytes,
            KeyFormat::Hex | KeyFormat::Passphrase => bytes.split(|&b| b == b'\n').next().unwrap_or(bytes),
        }
    }
}

/// A raw key is read for one byte more than it has, so that a longer file is refused.
pub(crate) fn read(resource: &str, location: &str, format: KeyFormat) -> Result<Material<'static>, Error> {
    let Some(path) = location.strip_prefix("file://").filter(|path| path.starts_with('/')) else {
        return Err(refused(resource, KeyRefusal::UnsupportedLocation(location.to_owned())));
    };
    let failed = |source: io::Error| Error::KeyFile {
        path: PathBuf::from(path),
        source,
    };
    let how = OpenHow::new().flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NOCTTY);
    let mut file = File::from(openat2(AT_FDCWD, path, how).map_err(|errno| failed(errno.into()))?);
    let limit = match format {
        KeyFormat::Raw => WrappingKey::LEN + 1,
        KeyFormat::Hex | KeyFormat::Passphrase => KEY_FILE_LIMIT,
    };
    let mut mem = secret_memory(limit)?;
    let mut len = 0;
    while len < limit {
        match file.read(&mut mem.as_mut_slice()[len..]) {
            Ok(0) => break,
            Ok(n) => len += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(failed(e)),
        }
        if format != KeyFormat::Raw && mem.as_slice()[..len].contains(&b'\n') {
            break;
        }
    }
    Ok(Material::Read(mem, len))
}

/// Checks material as `validate_key` does (`lib/libzfs/libzfs_crypto.c`), and makes the wrapping key from it as
/// `derive_key` does.
pub(crate) fn derive(
    resource: &str,
    format: KeyFormat,
    material: &[u8],
    salt: u64,
    iterations: u64,
    new: bool,
) -> Result<WrappingKey, Error> {
    let count = iterations as i32;
    let refusal = match format {
        KeyFormat::Raw if material.len() != WrappingKey::LEN => Some(KeyRefusal::RawKeyLength),
        KeyFormat::Hex if material.len() != 2 * WrappingKey::LEN || !material.iter().all(u8::is_ascii_hexdigit) => {
            Some(KeyRefusal::BadHexKey)
        }
        KeyFormat::Passphrase if material.contains(&0) => Some(KeyRefusal::NulInPassphrase),
        KeyFormat::Passphrase if new && !(MIN_PASSPHRASE_LEN..=MAX_PASSPHRASE_LEN).contains(&material.len()) => {
            Some(KeyRefusal::PassphraseLength)
        }
        KeyFormat::Passphrase if count < 1 => Some(KeyRefusal::UnusableIterations(iterations)),
        _ => None,
    };
    if let Some(reason) = refusal {
        return Err(refused(resource, reason));
    }
    let mut key = WrappingKey::zeroed()?;
    match format {
        KeyFormat::Raw => key.as_mut_bytes().copy_from_slice(material),
        KeyFormat::Hex => {
            for (byte, &[high, low]) in key.as_mut_bytes().iter_mut().zip(material.as_chunks::<2>().0) {
                *byte = (hex_digit(high) << 4) | hex_digit(low);
            }
        }
        KeyFormat::Passphrase => pbkdf2::hmac_sha1(
            &mut secret_memory(pbkdf2::STATE_LEN)?,
            material,
            &salt.to_le_bytes(),
            count as u32,
            key.as_mut_bytes(),
        )
        .map_err(|e| Error::Crypto(Box::new(e)))?,
    }
    Ok(key)
}

pub(crate) fn new_salt() -> Result<u64, Error> {
    loop {
        let mut bytes = [0; 8];
        openssl::rand::rand_bytes(&mut bytes).map_err(|e| Error::Crypto(Box::new(e)))?;
        let salt = u64::from_le_bytes(bytes);
        if salt != 0 {
            return Ok(salt);
        }
    }
}

pub(crate) fn refused(resource: &str, reason: KeyRefusal) -> Error {
    Error::KeyRefused {
        resource: resource.to_owned(),
        reason,
    }
}

fn secret_memory(len: usize) -> Result<SecretMem, Error> {
    SecretMem::with_capacity(len).map_err(|errno| Error::SecretMemory(truenas_zfs_ioctl::Errno(errno as i32)))
}

fn hex_digit(digit: u8) -> u8 {
    match digit {
        b'0'..=b'9' => digit - b'0',
        b'a'..=b'f' => digit - b'a' + 10,
        _ => digit - b'A' + 10,
    }
}

#[cfg(test)]
pub(crate) mod tests;
