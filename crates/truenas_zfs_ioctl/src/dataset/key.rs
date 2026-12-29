// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;

use truenas_nvpair::{NvList, NvValue};
use truenas_ros::secrets::SecretMem;

use crate::device::ZfsDevice;
use crate::error::{Errno, Error};
use crate::kernel::call::pack;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

const WRAPPING_KEY_LEN: usize = 32;
const HIDDEN_ARGS: &str = "hidden_args";
const DCP_CMD_NEW_KEY: u64 = 2;
const DCP_CMD_INHERIT: u64 = 3;
const DCP_CMD_FORCE_NEW_KEY: u64 = 4;
const DCP_CMD_FORCE_INHERIT: u64 = 5;

/// The key that wraps the encryption keys of the datasets under an encryption root, held in `memfd_secret` memory.
pub struct WrappingKey(SecretMem);

impl WrappingKey {
    /// The length of a wrapping key (`WRAPPING_KEY_LEN`, `include/sys/zio_crypt.h`).
    pub const LEN: usize = WRAPPING_KEY_LEN;

    /// A key of zeros, to be filled in place through [`WrappingKey::as_mut_bytes`].
    ///
    /// # Errors
    ///
    /// [`Error::SecretMemory`] when no `memfd_secret` memory can be had.
    pub fn zeroed() -> Result<Self, Error> {
        secret_memory(WRAPPING_KEY_LEN).map(Self)
    }

    /// The key.
    pub fn as_bytes(&self) -> &[u8; WRAPPING_KEY_LEN] {
        self.0.as_slice().try_into().expect("a region of the key's length")
    }

    /// The key, to be filled in place.
    pub fn as_mut_bytes(&mut self) -> &mut [u8; WRAPPING_KEY_LEN] {
        self.0.as_mut_slice().try_into().expect("a region of the key's length")
    }
}

/// Prints no part of the key.
impl fmt::Debug for WrappingKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WrappingKey(..)")
    }
}

/// What [`ZfsDevice::load_key`] loads.
#[derive(Clone, Copy, Debug)]
pub struct LoadKeyArgs<'a> {
    /// The encryption root.
    pub name: &'a str,
    /// Its wrapping key.
    pub key: &'a WrappingKey,
    /// Whether only to check the key, and leave it unloaded (`noop`).
    pub verify_only: bool,
}

/// What [`ZfsDevice::change_key`] changes.
#[derive(Clone, Copy, Debug)]
pub struct ChangeKeyArgs<'a> {
    /// The encrypted dataset.
    pub name: &'a str,
    /// What to wrap its keys with.
    pub change: KeyChange<'a>,
}

/// What [`ZfsDevice::change_key`] wraps a dataset's keys with.
#[derive(Clone, Copy, Debug)]
pub enum KeyChange<'a> {
    /// A new wrapping key, which makes the dataset an encryption root (`DCP_CMD_NEW_KEY`).
    NewKey {
        /// The properties stored with the key, as numbers but for `keylocation`: `keyformat`, `keylocation`,
        /// `pbkdf2salt` and `pbkdf2iters`. A dataset that is not an encryption root yet needs a `keylocation`, and
        /// one that is keeps its own when this has none.
        props: &'a NvList,
        /// The key.
        key: &'a WrappingKey,
    },
    /// The parent's wrapping key, so that the dataset stops being an encryption root (`DCP_CMD_INHERIT`).
    Inherit,
    /// The wrapping key the dataset has, which makes it an encryption root without rewrapping its keys, as a raw
    /// receive needs for a dataset that was an encryption root where it was sent from
    /// (`DCP_CMD_FORCE_NEW_KEY`). The kernel refuses it for an encryption root.
    ForceNewKey,
    /// The parent's encryption root, which a dataset that is an encryption root takes without rewrapping its keys,
    /// as a raw receive needs for a dataset that was not one where it was sent from (`DCP_CMD_FORCE_INHERIT`). The
    /// kernel refuses it for a dataset that is not an encryption root, or whose parent is not encrypted.
    ForceInherit,
}

impl ZfsDevice {
    /// Loads the wrapping key of an encryption root, which makes its datasets and those of the encryption roots
    /// beneath it that inherit it readable (`ZFS_IOC_LOAD_KEY`). The kernel unwraps the dataset's keys with it to
    /// check it (`spa_keystore_load_wkey`, `module/zfs/dsl_crypt.c`). The list that carries the key is packed straight
    /// into `memfd_secret` memory and reaches the kernel only from there, and the kernel keeps the key out of the pool
    /// history (`spa_history_log_nvl`, `module/zfs/spa_history.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EACCES` for a key that is not the dataset's, `EEXIST` when it is loaded already,
    /// `EINVAL` for a dataset that is not an encryption root, `ENOENT` when no dataset has the name, and `EPERM`
    /// without the permission to load it. [`Error::SecretMemory`] when no `memfd_secret` memory can be had.
    pub fn load_key(&self, args: &LoadKeyArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::LoadKey;
        let mut list = NvList::new();
        if args.verify_only {
            list.push("noop", NvValue::Boolean).expect("a short name");
        }
        let payload = secret_payload(ioc, None, list, args.key)?;
        let input = ZfsCmd::named(args.name)?;
        self.legacy(ioc, &input, payload.as_slice()).map(drop)
    }

    /// Unloads the wrapping key of an encryption root (`ZFS_IOC_UNLOAD_KEY`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EACCES` when the dataset has no loaded key of its own, which is so for a dataset that
    /// is not an encryption root (`spa_keystore_unload_wkey_impl`, `module/zfs/dsl_crypt.c`), `EBUSY` while a dataset
    /// that needs the key is mounted or open, and `EPERM` without the permission.
    pub fn unload_key(&self, name: &str) -> Result<(), Error> {
        let input = ZfsCmd::named(name)?;
        self.legacy(Ioc::UnloadKey, &input, &[]).map(drop)
    }

    /// Wraps the keys of an encrypted dataset with a new wrapping key, or with its parent's (`ZFS_IOC_CHANGE_KEY`).
    /// The kernel checks that the dataset is not a clone, that the keys it needs are loaded, and for an inherited key
    /// that the dataset is an encryption root under an encrypted parent (`spa_keystore_change_key_check`,
    /// `module/zfs/dsl_crypt.c`). It does not check the salt or the iteration count of a passphrase. It does not check
    /// for the root dataset of a pool either, whose missing parent it dereferences, so an inherit must not be sent for
    /// one, as libzfs never sends it (`zfs_crypto_rewrap`, `lib/libzfs/libzfs_crypto.c`). The list that carries a new
    /// key is packed straight into `memfd_secret` memory and reaches the kernel only from there.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EACCES` when a key it needs is not loaded, `EINVAL` for a change the kernel refuses,
    /// and `EPERM` without the permission. [`Error::SecretMemory`] when no `memfd_secret` memory can be had.
    pub fn change_key(&self, args: &ChangeKeyArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::ChangeKey;
        let (command, new_key) = match args.change {
            KeyChange::NewKey { props, key } => (DCP_CMD_NEW_KEY, Some((props, key))),
            KeyChange::Inherit => (DCP_CMD_INHERIT, None),
            KeyChange::ForceNewKey => (DCP_CMD_FORCE_NEW_KEY, None),
            KeyChange::ForceInherit => (DCP_CMD_FORCE_INHERIT, None),
        };
        let mut list = NvList::new();
        list.push("crypt_cmd", command).expect("a short name");
        let input = ZfsCmd::named(args.name)?;
        match new_key {
            Some((props, key)) => {
                list.push("props", NvValue::Nvlist(props.clone()))
                    .expect("a short name");
                let payload = secret_payload(ioc, None, list, key)?;
                self.legacy(ioc, &input, payload.as_slice()).map(drop)
            }
            None => self.legacy(ioc, &input, &pack(ioc, &list)?).map(drop),
        }
    }

    pub(crate) fn new_style_keyed(
        &self,
        ioc: Ioc,
        name: &str,
        list: NvList,
        key: Option<&WrappingKey>,
    ) -> Result<NvList, Error> {
        match key {
            Some(key) => self
                .kernel
                .new_style_packed(ioc, name, secret_payload(ioc, None, list, key)?.as_slice()),
            None => self.kernel.new_style(ioc, name, &list),
        }
    }
}

fn secret_memory(len: usize) -> Result<SecretMem, Error> {
    SecretMem::with_capacity(len).map_err(|errno| Error::SecretMemory(Errno(errno as i32)))
}

/// The key is the 32 bytes before the end markers of the two lists, four bytes each (`nvs_native_nvl_fini`,
/// `module/nvpair/nvpair.c`).
pub(crate) fn secret_payload(
    ioc: Ioc,
    before: Option<&NvList>,
    mut list: NvList,
    key: &WrappingKey,
) -> Result<SecretMem, Error> {
    let mut hidden = NvList::new();
    hidden
        .push("wkeydata", vec![0u8; WRAPPING_KEY_LEN])
        .expect("a short name");
    list.push(HIDDEN_ARGS, NvValue::Nvlist(hidden)).expect("a short name");
    let encode = |source| Error::Encode { ioc, source };
    let split = before.map_or(Ok(0), NvList::packed_size).map_err(encode)?;
    let mut payload = secret_memory(split + list.packed_size().map_err(encode)?)?;
    let bytes = payload.as_mut_slice();
    let (first, rest) = bytes.split_at_mut(split);
    if let Some(before) = before {
        before.pack_native_into(first).map_err(encode)?;
    }
    list.pack_native_into(rest).map_err(encode)?;
    let start = bytes.len() - WRAPPING_KEY_LEN - 8;
    bytes[start..start + WRAPPING_KEY_LEN].copy_from_slice(key.as_bytes());
    Ok(payload)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::testing::{enum_body, fake, in_secret_memory, name, secret_memory, zfs_source};

    type Sent = Arc<Mutex<Vec<(Ioc, String, Option<NvList>, Option<bool>)>>>;

    fn kernel() -> (ZfsDevice, Sent) {
        let sent = Sent::default();
        let seen = Arc::clone(&sent);
        let dev = fake(move |ioc, cmd, src, _| {
            let list = (!src.is_empty()).then(|| NvList::unpack(src).unwrap());
            let secret = (!src.is_empty()).then(|| in_secret_memory(src.as_ptr() as usize));
            seen.lock().unwrap().push((ioc, name(cmd), list, secret));
            Ok(())
        });
        (dev, sent)
    }

    fn key(byte: u8) -> WrappingKey {
        let mut key = WrappingKey::zeroed().unwrap();
        for (i, b) in key.as_mut_bytes().iter_mut().enumerate() {
            *b = byte ^ i as u8;
        }
        key
    }

    fn hidden(key: &WrappingKey) -> NvValue {
        let mut hidden = NvList::new();
        hidden.push("wkeydata", key.as_bytes().to_vec()).unwrap();
        NvValue::Nvlist(hidden)
    }

    #[test]
    fn a_key_reaches_the_kernel_under_hidden_args_and_only_from_secret_memory() {
        if !secret_memory() {
            return;
        }
        let (dev, sent) = kernel();
        let (first, second) = (key(0x5a), key(0xc3));
        let mut props = NvList::new();
        props.push("keyformat", 3u64).unwrap();
        props.push_string("keylocation", "prompt").unwrap();
        for verify_only in [false, true] {
            dev.load_key(&LoadKeyArgs {
                name: "tank/enc",
                key: &first,
                verify_only,
            })
            .unwrap();
        }
        dev.change_key(&ChangeKeyArgs {
            name: "tank/enc",
            change: KeyChange::NewKey {
                props: &props,
                key: &second,
            },
        })
        .unwrap();
        let mut load = NvList::new();
        load.push(HIDDEN_ARGS, hidden(&first)).unwrap();
        let mut check = NvList::new();
        check.push("noop", NvValue::Boolean).unwrap();
        check.push(HIDDEN_ARGS, hidden(&first)).unwrap();
        let mut change = NvList::new();
        change.push("crypt_cmd", DCP_CMD_NEW_KEY).unwrap();
        change.push("props", NvValue::Nvlist(props)).unwrap();
        change.push(HIDDEN_ARGS, hidden(&second)).unwrap();
        let call = |ioc, list| (ioc, "tank/enc".to_owned(), Some(list), Some(true));
        assert_eq!(
            *sent.lock().unwrap(),
            [
                call(Ioc::LoadKey, load),
                call(Ioc::LoadKey, check),
                call(Ioc::ChangeKey, change)
            ]
        );
    }

    #[test]
    fn unloading_sends_no_list_and_inheriting_or_forcing_sends_only_the_command() {
        let (dev, sent) = kernel();
        dev.unload_key("tank/enc").unwrap();
        for change in [KeyChange::Inherit, KeyChange::ForceNewKey, KeyChange::ForceInherit] {
            dev.change_key(&ChangeKeyArgs {
                name: "tank/enc/child",
                change,
            })
            .unwrap();
        }
        let command = |number: u64| {
            let mut list = NvList::new();
            list.push("crypt_cmd", number).unwrap();
            (Ioc::ChangeKey, "tank/enc/child".to_owned(), Some(list))
        };
        let sent: Vec<_> = sent
            .lock()
            .unwrap()
            .iter()
            .map(|(ioc, name, list, _)| (*ioc, name.clone(), list.clone()))
            .collect();
        assert_eq!(
            sent,
            [
                (Ioc::UnloadKey, "tank/enc".to_owned(), None),
                command(DCP_CMD_INHERIT),
                command(DCP_CMD_FORCE_NEW_KEY),
                command(DCP_CMD_FORCE_INHERIT)
            ]
        );
    }

    #[test]
    fn key_change_commands_match_the_zfs_tree() {
        let Some(header) = zfs_source("include/sys/dsl_crypt.h") else {
            return;
        };
        let body = enum_body(&header, "typedef enum dcp_cmd {", "} dcp_cmd_t;");
        let names: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("DCP_CMD_"))
            .map(|l| l.split([',', ' ']).next().unwrap())
            .collect();
        assert!(body.contains("DCP_CMD_NONE = 0,"));
        let number = |name| names.iter().position(|&n| n == name).unwrap() as u64;
        assert_eq!(
            [
                number("DCP_CMD_NEW_KEY"),
                number("DCP_CMD_INHERIT"),
                number("DCP_CMD_FORCE_NEW_KEY"),
                number("DCP_CMD_FORCE_INHERIT")
            ],
            [
                DCP_CMD_NEW_KEY,
                DCP_CMD_INHERIT,
                DCP_CMD_FORCE_NEW_KEY,
                DCP_CMD_FORCE_INHERIT
            ]
        );
    }

    #[test]
    fn a_key_is_never_printed() {
        if !secret_memory() {
            return;
        }
        assert_eq!(format!("{:?}", key(0x41)), "WrappingKey(..)");
    }
}
