// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::{CreateArgs, CreateKind, Errno, Ioc, ObjsetMask, WrappingKey};

use super::encryption::{KeyFormat, NewEncryption, NewKey, NewKeySource, ZIO_CRYPT_ON, is_off, new_key};
use super::mount::not_mounted;
use super::name::check_new_name;
use super::set::{applies, copies_refused, put_resource_value, resource_rule, too_many_copies_if_encrypted};
use super::{ResourceRefusal, ZfsType, kind_of, pool_of, resource_refused};
use crate::error::Error;
use crate::pool::{PoolConfig, SPA_VERSION_REFRESERVATION, Vdev};
use crate::props::set::{Changes, encode_new, refused};
use crate::props::{NewValue, PropertyRefusal, ZfsProp};
use crate::zfs::Zfs;
use crate::zfs::log::{Json, json_object};

const AUTO: &str = "auto";

pub(crate) fn auto_refreservation(changes: &Changes, kind: ZfsType) -> Result<bool, Error> {
    let auto = matches!(changes.get(ZfsProp::Refreservation.name()), Some(NewValue::Text(text)) if text == AUTO);
    if auto && kind != ZfsType::Volume {
        return Err(refused(
            ZfsProp::Refreservation.name(),
            PropertyRefusal::BadValue("can be auto only for a volume"),
        ));
    }
    Ok(auto)
}

/// The kind of resource [`Zfs::create_resource`] creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NewResource {
    /// A filesystem.
    Filesystem,
    /// A volume of `size` bytes, a multiple of its `volblocksize`. It is sparse, with no `refreservation`, unless
    /// one is set, as truenas_pylibzfs creates volumes.
    Volume {
        /// The `volsize`.
        size: u64,
    },
}

/// What [`Zfs::create_resource`] creates: a filesystem or volume with the properties that [`CreateResourceArgs::set`]
/// took.
#[derive(Clone, Debug)]
pub struct CreateResourceArgs<'a> {
    /// The new resource's full name.
    pub name: &'a str,
    /// Whether it is a filesystem or a volume.
    pub kind: NewResource,
    /// The key that makes it a new encryption root, or `None` for the parent's encryption and key, if it has any.
    pub encryption: Option<NewEncryption<'a>>,
    /// Whether the missing ancestors are created too, as filesystems with no properties of their own, as
    /// `zfs create -p` creates them. A name taken by a resource of the kind asked for is then no error, and nothing
    /// is created or logged. A name taken by the other kind is refused, as `zfs create -p` refuses it.
    pub parents: bool,
    /// Whether a new filesystem, and each ancestor [`CreateResourceArgs::parents`] creates, is mounted once it is
    /// created and logged, as `zfs create` mounts them: only with `canmount=on`, and not at a `mountpoint` of
    /// `none` or `legacy`. A volume is never mounted.
    pub mount: bool,
    changes: Changes,
}

impl<'a> CreateResourceArgs<'a> {
    /// A resource of `kind` with no properties of its own yet, no key of its own and no missing ancestors created.
    pub fn new(name: &'a str, kind: NewResource) -> Self {
        Self {
            name,
            kind,
            encryption: None,
            parents: false,
            mount: false,
            changes: Changes::default(),
        }
    }

    /// Adds a property to set at creation, by the name of a [`ZfsProp`] or of a user property, replacing what was given
    /// for it before, with values as for [`SetResourcePropertiesArgs::set`](crate::SetResourcePropertiesArgs::set). It
    /// takes the properties set only at creation too, such as `volblocksize`, `normalization` or `encryption`, the name
    /// of a cipher that a resource under an encrypted parent may take with the parent's key. A volume's
    /// `refreservation` also takes `auto`, which reserves what the volume can write, as libzfs works it out.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for a read-only property, for `volsize` and the properties of a key, which
    /// [`CreateResourceArgs::kind`] and [`CreateResourceArgs::encryption`] give, for a `volblocksize` that is not a
    /// power of two of at least 512, and for the values that
    /// [`SetResourcePropertiesArgs::set`](crate::SetResourcePropertiesArgs::set) refuses.
    pub fn set(&mut self, property: impl AsRef<str>, value: impl Into<NewValue>) -> Result<&mut Self, Error> {
        put_new(&mut self.changes, property.as_ref(), value.into())?;
        Ok(self)
    }
}

pub(crate) fn put_new(changes: &mut Changes, name: &str, given: NewValue) -> Result<(), Error> {
    put_resource_value(changes, name, given, |prop, given| match prop {
        ZfsProp::Volsize | ZfsProp::Keyformat | ZfsProp::Keylocation | ZfsProp::Pbkdf2Iters => {
            Err(PropertyRefusal::GivenByArgs)
        }
        prop => encode_new(prop, given).and_then(|value| resource_rule(prop, value)),
    })
}

/// The properties a pool's new root filesystem is created with, after the checks of `zfs_create` and
/// `zfs_crypto_create` that `zpool_create` makes on them (`lib/libzfs/libzfs_pool.c`).
pub(crate) fn root_dataset_props(
    pool: &str,
    changes: &Changes,
    encryption: Option<&NewEncryption<'_>>,
) -> Result<(NvList, Option<WrappingKey>), Error> {
    for name in changes.names() {
        applies(name, ZfsType::Filesystem)?;
    }
    let mut sent = changes.clone();
    normalization_rules(&mut sent)?;
    auto_refreservation(&sent, ZfsType::Filesystem)?;
    refuse_off_with_key(&sent, encryption)?;
    let cipher = ZfsProp::Encryption.name();
    let encrypted = encryption.is_some();
    if !encrypted && sent.get(cipher).is_some_and(|given| !is_off(given)) {
        return Err(cipher_without_key());
    }
    if encrypted && too_many_copies_if_encrypted(&sent) {
        return Err(copies_refused());
    }
    let new = encryption.map(|encryption| new_key(pool, encryption)).transpose()?;
    let props = props_with_key(sent, new.as_ref(), changes.get(cipher).is_some())?;
    Ok((props, new.map(|new| new.key)))
}

fn refuse_off_with_key(sent: &Changes, encryption: Option<&NewEncryption<'_>>) -> Result<(), Error> {
    if encryption.is_some() && sent.get(ZfsProp::Encryption.name()).is_some_and(is_off) {
        return Err(refused(
            ZfsProp::Encryption.name(),
            PropertyRefusal::BadValue("must be on for a new encryption root"),
        ));
    }
    Ok(())
}

fn cipher_without_key() -> Error {
    refused(
        ZfsProp::Encryption.name(),
        PropertyRefusal::BadValue("needs a key of its own, since nothing above it is encrypted"),
    )
}

fn props_with_key(mut sent: Changes, new: Option<&NewKey<'_>>, cipher_given: bool) -> Result<NvList, Error> {
    if new.is_some() && !cipher_given {
        sent.put(ZfsProp::Encryption.name(), NewValue::Number(ZIO_CRYPT_ON));
    }
    let mut props = sent.to_nvlist()?;
    if let Some(new) = new {
        props.extend(new.props.iter().cloned());
    }
    Ok(props)
}

impl Zfs {
    /// Creates a filesystem or volume with the properties in `args` (`ZFS_IOC_CREATE`), after the checks of
    /// `zfs_create` that the kernel does not make (`lib/libzfs/libzfs_dataset.c`): that the name is one libzfs gives a
    /// new resource, that each property applies to the kind, that the parent is a filesystem, and that a volume's
    /// size is a multiple of its `volblocksize`. As
    /// `zfs_valid_proplist` does, a `normalization` other than `none` turns `utf8only` on unless it is set, and
    /// `utf8only=off` turns `normalization` off unless it is set, since the kernel would turn `utf8only` on for a
    /// `normalization` it inherits. A volume's `refreservation=auto` is worked out from the pool's top-level vdevs
    /// as `zfs_create_fix_auto_resv` does it, for one copy.
    ///
    /// A new encryption root's key is checked and made as for [`Zfs::change_encryption_key`], and its `encryption`
    /// is `on` unless it is set, as truenas_pylibzfs creates one. A key given as material leaves `keylocation` at
    /// `prompt`. Without a key of its own, the resource takes its parent's encryption and key, which must be loaded.
    ///
    /// It shares nothing, and mounts nothing but with [`CreateResourceArgs::mount`], as truenas_pylibzfs creates. A
    /// new volume's device node appears once udev has made it, and udev opens the volume while it does, so that
    /// destroying it right away can fail with `EBUSY`. Once it is created, it logs
    /// `zfs create <name> with properties: <JSON>` to the pool's history, as truenas_pylibzfs words it, with `-p`
    /// before the name when [`CreateResourceArgs::parents`] is set, and then mounts it.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] for a name libzfs would not give a new resource ([`ResourceRefusal::BadName`]),
    /// which it checks first, a pool's name, a missing parent, a parent that is not a filesystem, or a name that is
    /// taken. [`Error::PropertyRefused`] for a property that does not apply to the kind, a size that is zero or not a
    /// multiple of `volblocksize`, `refreservation=auto` for a filesystem, `encryption=off` with a key, a cipher
    /// without a key where nothing above the resource is encrypted, whose encryption it reads only then, as
    /// `zfs_crypto_create` refuses it (`lib/libzfs/libzfs_crypto.c`), a `recordsize` or `volblocksize` larger than
    /// the pool's largest block, which it reads with
    /// `ZFS_IOC_POOL_GET_PROPS` only when one is given, or `copies=3` for a resource that is to be encrypted, whose
    /// encryption it reads from the nearest ancestor that exists only then. [`Error::NoSuchPool`] when there is no such
    /// pool. Those of [`Zfs::change_encryption_key`] for the key. All of these come before anything is created.
    /// [`Error::Ioctl`] with [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) naming each property the kernel
    /// could not set, with no resource left, `EACCES` when the parent's key is not loaded, `ENOTSUP` for a property the
    /// pool's features do not allow, and `EPERM` without the permission. [`Error::NotMounted`] when the filesystem
    /// was created but could not be mounted. [`Error::HistoryNotLogged`] when the resource was created, and mounted
    /// if asked, but the line could not be logged.
    pub fn create_resource(&self, args: &CreateResourceArgs<'_>) -> Result<(), Error> {
        let (kind, ioc_kind) = match args.kind {
            NewResource::Filesystem => (ZfsType::Filesystem, CreateKind::Filesystem),
            NewResource::Volume { .. } => (ZfsType::Volume, CreateKind::Volume),
        };
        check_new_name(args.name, kind.as_types())?;
        for name in args.changes.names() {
            applies(name, kind)?;
        }
        let mut sent = Changes::default();
        if let NewResource::Volume { size } = args.kind {
            sent.put(ZfsProp::Volsize.name(), NewValue::Number(size));
        }
        for (name, value) in args.changes.iter() {
            sent.put(name, value.clone());
        }
        normalization_rules(&mut sent)?;
        let auto = auto_refreservation(&sent, kind)?;
        let block = match sent.get(ZfsProp::Volblocksize.name()) {
            Some(NewValue::Number(block)) => *block,
            _ => ZfsProp::Volblocksize.desc().default_number,
        };
        if let NewResource::Volume { size } = args.kind {
            let rule = match size {
                0 => Some("cannot be zero"),
                _ if !size.is_multiple_of(block) => Some("must be a multiple of volblocksize"),
                _ => None,
            };
            if let Some(rule) = rule {
                return Err(refused(ZfsProp::Volsize.name(), PropertyRefusal::BadValue(rule)));
            }
        }
        let cipher = ZfsProp::Encryption.name();
        refuse_off_with_key(&sent, args.encryption.as_ref())?;
        if !args.name.contains('/') {
            return Err(resource_refused(args.name, ResourceRefusal::IsPool));
        }
        self.refuse_oversized_blocks(pool_of(args.name), &sent)?;
        let Some((inherits_from, missing)) = self.placement(args.name, kind, args.parents)? else {
            return Ok(());
        };
        if too_many_copies_if_encrypted(&sent) {
            let encrypted = match sent.get(cipher) {
                _ if args.encryption.is_some() => true,
                Some(given) => !is_off(given),
                None => self.encrypted(inherits_from)?,
            };
            if encrypted {
                return Err(copies_refused());
            }
        }
        let keyless = args.encryption.is_none() && sent.get(cipher).is_some_and(|given| !is_off(given));
        if keyless && !self.encrypted(inherits_from)? {
            return Err(cipher_without_key());
        }
        let new = match &args.encryption {
            Some(encryption) => Some(new_key(args.name, encryption)?),
            None => None,
        };
        if let (true, NewResource::Volume { size }) = (auto, args.kind) {
            let config = self.pool_config_for(args.name)?;
            let reservation = auto_reservation(&config.vdev_tree.children, size, block);
            sent.put(ZfsProp::Refreservation.name(), NewValue::Number(reservation));
        }
        self.create_missing(&missing)?;
        let cipher_given = args.changes.get(cipher).is_some();
        let props = props_with_key(sent, new.as_ref(), cipher_given)?;
        self.device().create(&CreateArgs {
            name: args.name,
            kind: ioc_kind,
            props: (!props.is_empty()).then_some(&props),
            key: new.as_ref().map(|new| &new.key),
        })?;
        let logged = self.log(|| {
            let mut shown: Vec<(&str, Json)> = Vec::new();
            if let NewResource::Volume { size } = args.kind {
                shown.push((ZfsProp::Volsize.name(), Json::Text(size.to_string())));
            }
            shown.extend(args.changes.shown_pairs::<ZfsProp>());
            if let Some(encryption) = &args.encryption {
                if let NewKeySource::Location(location) = encryption.key {
                    shown.push((ZfsProp::Keylocation.name(), Json::Text(location.to_owned())));
                }
                shown.push((
                    ZfsProp::Keyformat.name(),
                    Json::Text(encryption.format.name().to_owned()),
                ));
                if encryption.format == KeyFormat::Passphrase {
                    shown.push((ZfsProp::Pbkdf2Iters.name(), Json::Number(encryption.pbkdf2_iterations)));
                }
                if !cipher_given {
                    shown.push((ZfsProp::Encryption.name(), Json::Text("on".to_owned())));
                }
            }
            let parents = if args.parents { "-p " } else { "" };
            match shown.is_empty() {
                true => format!("zfs create {parents}{}", args.name),
                false => format!(
                    "zfs create {parents}{} with properties: {}",
                    args.name,
                    json_object(shown)
                ),
            }
        });
        if args.mount {
            self.mount_created(&missing).map_err(|e| not_mounted(args.name, e))?;
            if matches!(args.kind, NewResource::Filesystem) {
                self.mount_new(args.name).map_err(|e| not_mounted(args.name, e))?;
            }
        }
        logged
    }

    pub(crate) fn placement<'n>(
        &self,
        name: &'n str,
        kind: ZfsType,
        parents: bool,
    ) -> Result<Option<(&'n str, Vec<&'n str>)>, Error> {
        let Some((parent, _)) = name.rsplit_once('/') else {
            return Err(resource_refused(name, ResourceRefusal::IsPool));
        };
        if parents {
            match self.kind_if_any(name)? {
                Some(found) if found == kind => return Ok(None),
                Some(ZfsType::Filesystem | ZfsType::Volume) => {
                    return Err(resource_refused(name, ResourceRefusal::Exists));
                }
                _ => {}
            }
            return self.missing_ancestors(name).map(Some);
        }
        match self.kind_if_any(parent)? {
            Some(ZfsType::Filesystem) => {}
            Some(_) => {
                return Err(resource_refused(
                    name,
                    ResourceRefusal::ParentNotFilesystem(parent.into()),
                ));
            }
            None if self.kind_if_any(pool_of(parent))?.is_none() => {
                return Err(Error::NoSuchPool(pool_of(parent).to_owned()));
            }
            None => return Err(resource_refused(name, ResourceRefusal::NoParent(parent.to_owned()))),
        }
        if self.taken(name)? {
            return Err(resource_refused(name, ResourceRefusal::Exists));
        }
        Ok(Some((parent, Vec::new())))
    }

    pub(crate) fn taken(&self, name: &str) -> Result<bool, Error> {
        Ok(matches!(
            self.kind_if_any(name)?,
            Some(ZfsType::Filesystem | ZfsType::Volume)
        ))
    }

    pub(crate) fn kind_if_any(&self, name: &str) -> Result<Option<ZfsType>, Error> {
        match self.objset_if_any(name, ObjsetMask::empty())? {
            Some(objset) => Ok(Some(kind_of(Ioc::ObjsetStats, name, &objset.stats)?.0)),
            None => Ok(None),
        }
    }

    pub(crate) fn missing_ancestors<'n>(&self, name: &'n str) -> Result<(&'n str, Vec<&'n str>), Error> {
        let mut missing = Vec::new();
        for (at, _) in name.rmatch_indices('/') {
            let ancestor = &name[..at];
            match self.kind_if_any(ancestor)? {
                Some(ZfsType::Filesystem) => return Ok((ancestor, missing)),
                Some(_) => {
                    return Err(resource_refused(
                        name,
                        ResourceRefusal::ParentNotFilesystem(ancestor.to_owned()),
                    ));
                }
                None => missing.push(ancestor),
            }
        }
        Err(Error::NoSuchPool(pool_of(name).to_owned()))
    }

    pub(crate) fn mount_created(&self, missing: &[&str]) -> Result<(), Error> {
        for &ancestor in missing.iter().rev() {
            self.mount_new(ancestor)?;
        }
        Ok(())
    }

    pub(crate) fn create_missing(&self, missing: &[&str]) -> Result<(), Error> {
        for &ancestor in missing.iter().rev() {
            match self.device().create(&CreateArgs {
                name: ancestor,
                ..CreateArgs::default()
            }) {
                Err(e) if e.errno() != Some(Errno::EEXIST) => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }
}

fn normalization_rules(sent: &mut Changes) -> Result<(), Error> {
    let chosen = |prop: ZfsProp| match sent.get(prop.name()) {
        Some(NewValue::Number(n)) => Some(*n != 0),
        _ => None,
    };
    match (chosen(ZfsProp::Normalize), chosen(ZfsProp::Utf8only)) {
        (Some(true), None) => sent.put(ZfsProp::Utf8only.name(), NewValue::Number(1)),
        (Some(true), Some(false)) => {
            return Err(refused(
                ZfsProp::Utf8only.name(),
                PropertyRefusal::BadValue("must be on when normalization is not none"),
            ));
        }
        (None, Some(false)) => sent.put(ZfsProp::Normalize.name(), NewValue::Number(0)),
        _ => {}
    }
    Ok(())
}

const SPA_OLD_MAXBLOCKSIZE: u64 = 1 << 17;
const SPA_MINBLOCKSHIFT: u32 = 9;
const DN_MAX_INDBLKSHIFT: u32 = 17;
const DNODES_PER_LEVEL: u64 = 1 << (DN_MAX_INDBLKSHIFT - 7);
const SPA_DVAS_PER_BP: u64 = 3;

impl Zfs {
    pub(crate) fn pool_config_for(&self, resource: &str) -> Result<PoolConfig, Error> {
        let stats = self.device().pool_stats(pool_of(resource))?;
        PoolConfig::new(Ioc::PoolStats, &stats.config)
    }
}

pub(crate) fn reservation_prop(config: &PoolConfig) -> ZfsProp {
    match config.version >= SPA_VERSION_REFRESERVATION {
        true => ZfsProp::Refreservation,
        false => ZfsProp::Reservation,
    }
}

/// The `refreservation` that `auto` gives a volume, as `zvol_auto_resv` asks `zvol_volsize_to_reservation` for it
/// (`lib/libzfs/libzfs_dataset.c`). It wraps where libzfs's arithmetic does.
pub(crate) fn auto_reservation(top_level: &[Vdev], size: u64, block: u64) -> u64 {
    let copies = 1;
    let mut blocks = size / block;
    let data = data_size(top_level, blocks, block);
    let mut indirect = 7;
    while blocks > 1 {
        blocks += DNODES_PER_LEVEL - 1;
        blocks /= DNODES_PER_LEVEL;
        indirect += blocks;
    }
    indirect *= SPA_DVAS_PER_BP.min(copies + 1);
    indirect <<= DN_MAX_INDBLKSHIFT;
    data.wrapping_mul(copies).wrapping_add(indirect)
}

/// What `blocks` blocks of `block` bytes take on the RAID-Z or dRAID vdev that grows them most (`volsize_from_vdevs`,
/// `lib/libzfs/libzfs_dataset.c`). The arithmetic wraps where libzfs's does.
fn data_size(top_level: &[Vdev], blocks: u64, block: u64) -> u64 {
    let mut most = 0;
    for vdev in top_level {
        let (Some(parity), Some(ashift)) = (vdev.nparity, vdev.ashift) else {
            continue;
        };
        let disks = match vdev.vdev_type.as_str() {
            "raidz" => vdev.children.len() as u64,
            "draid" => match vdev.draid_ndata {
                Some(data) => data.wrapping_add(parity),
                None => continue,
            },
            _ => continue,
        };
        let asize = |psize| match vdev.vdev_type.as_str() {
            "raidz" => raidz_asize(disks, parity, ashift, psize),
            _ => draid_asize(disks, parity, ashift, psize),
        };
        let (Some(typical), Some(asize)) = (asize(SPA_OLD_MAXBLOCKSIZE), asize(block)) else {
            continue;
        };
        let Some(scaled) = blocks.wrapping_mul(asize).checked_div(typical >> SPA_MINBLOCKSHIFT) else {
            continue;
        };
        most = most.max(scaled.saturating_mul(SPA_OLD_MAXBLOCKSIZE >> SPA_MINBLOCKSHIFT));
    }
    match most {
        0 => blocks.wrapping_mul(block),
        most => most,
    }
}

/// What a block of `psize` bytes takes on a RAID-Z vdev (`vdev_raidz_psize_to_asize`, `lib/libzfs/libzfs_dataset.c`).
fn raidz_asize(disks: u64, parity: u64, ashift: u64, psize: u64) -> Option<u64> {
    let data = disks.wrapping_sub(parity);
    let ashift = u32::try_from(ashift).ok().filter(|&ashift| ashift < u64::BITS)?;
    let mut sectors = ((psize - 1) >> ashift) + 1;
    sectors = sectors.wrapping_add(parity.wrapping_mul(sectors.wrapping_add(data.wrapping_sub(1)).checked_div(data)?));
    let row = parity.wrapping_add(1);
    Some(
        sectors
            .wrapping_add(row.wrapping_sub(1))
            .checked_div(row)?
            .wrapping_mul(row)
            << ashift,
    )
}

/// What a block of `psize` bytes takes on a dRAID vdev (`vdev_draid_psize_to_asize`, `lib/libzfs/libzfs_dataset.c`).
fn draid_asize(disks: u64, parity: u64, ashift: u64, psize: u64) -> Option<u64> {
    let data = disks.wrapping_sub(parity);
    let ashift = u32::try_from(ashift).ok().filter(|&ashift| ashift < u64::BITS)?;
    let rows = (psize - 1).checked_div(data << ashift)? + 1;
    Some(rows.wrapping_mul(disks) << ashift)
}

#[cfg(test)]
pub(crate) mod tests;
