// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::borrow::Cow;

use truenas_ros::mount::{Atime, MntFlags, MountAttr, MountSetattr};
use truenas_zfs_ioctl::{Errno, InheritPropArgs, SetPropsArgs};

use super::create::{auto_refreservation, auto_reservation, reservation_prop};
use super::encryption::ZIO_CRYPT_OFF;
use super::mount::{Changelist, on};
use super::mounts::{MountLookup, set_mount_flags};
use super::share::share_value_valid;
use super::{ResourceArgs, ZfsType, pool_of};
use crate::error::Error;
use crate::pool::altroot::Altroot;
use crate::props::set::{Changes, encode, is_inheritable_user_name, is_user_name, refused, text_value};
use crate::props::{NewValue, Prop, PropertyRefusal, Source, Value, ZfsProp, ZfsPropSet, ZfsProps};
use crate::zfs::Zfs;

/// What [`Zfs::set_resource_properties`] sets: the properties that [`SetResourcePropertiesArgs::set`] took, on a
/// filesystem, volume or snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetResourcePropertiesArgs<'a> {
    /// The full name of the filesystem, volume or snapshot.
    pub resource: &'a str,
    /// Whether a new `mountpoint`, and `canmount=off` on a mounted filesystem, move its mounts, as `zfs set` and
    /// truenas_pylibzfs's `set_properties(remount=True)` move them. [`SetResourcePropertiesArgs::new`] sets it.
    /// Without it the mounts stay where they are until the filesystem is next mounted.
    pub remount: bool,
    changes: Changes,
}

impl Default for SetResourcePropertiesArgs<'_> {
    fn default() -> Self {
        Self::new("")
    }
}

impl<'a> SetResourcePropertiesArgs<'a> {
    /// Nothing to set yet on `resource`, with [`SetResourcePropertiesArgs::remount`].
    pub fn new(resource: &'a str) -> Self {
        Self {
            resource,
            remount: true,
            changes: Changes::default(),
        }
    }

    /// Adds a property to set, by the name of a [`ZfsProp`] or of a user property, replacing what was given for
    /// it before. A size is a number of bytes, a number property takes `none` as libzfs does, and an index property
    /// takes the name of a value. Only a user property has no limit on its text but the kernel's.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for a property that is read-only or set only at creation, a value of the wrong
    /// kind, a name that no value of an index property has, text longer than libzfs takes, a `recordsize` that is not
    /// a power of two of at least 512, a `mountpoint` that is not `none`, `legacy` or an absolute path, a
    /// `special_small_blocks` above 16 MiB, a `sharenfs` or `sharesmb` that libshare would not take on Linux, a
    /// `keylocation` other than `none`, `prompt` or a URI that libzfs takes, and any `mlslabel`, which Linux does not
    /// have, as `zfs_valid_proplist` refuses them (`lib/libzfs/libzfs_dataset.c`). The kernel stores most of these
    /// without a check, and refuses a bad `keylocation` or any `mlslabel` without saying why. A volume's
    /// `refreservation` also takes `auto`, as for
    /// [`CreateResourceArgs::set`](crate::CreateResourceArgs::set).
    pub fn set(&mut self, property: impl AsRef<str>, value: impl Into<NewValue>) -> Result<&mut Self, Error> {
        put_resource_value(&mut self.changes, property.as_ref(), value.into(), settable)?;
        Ok(self)
    }
}

/// What [`Zfs::inherit_resource_property`] clears.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InheritResourcePropertyArgs<'a> {
    /// The full name of the filesystem, volume or snapshot.
    pub resource: &'a str,
    /// The name of a [`ZfsProp`] or of a user property.
    pub property: &'a str,
    /// Where the value comes from once the local one is gone.
    pub source: InheritSource,
}

/// Where a property's value comes from once [`Zfs::inherit_resource_property`] clears the local one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum InheritSource {
    /// The parent's value, or the default where the property is not inherited, as `zfs inherit` does.
    #[default]
    Parent,
    /// The value received from a send stream, if there is one, as `zfs inherit -S` does. Properties that are not
    /// inherited go back to theirs too.
    Received,
}

const MOUNT_PROPS: ZfsPropSet = ZfsPropSet::of(&[
    ZfsProp::Atime,
    ZfsProp::Relatime,
    ZfsProp::Devices,
    ZfsProp::Exec,
    ZfsProp::Setuid,
    ZfsProp::Readonly,
]);

/// The flags of a mount that follow the properties in `changed` (`zfs_add_options_setattr`,
/// `lib/libzfs/os/linux/libzfs_mount_os.c`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MountFlags {
    set: MountAttr,
    clear: MountAttr,
    atime: Option<Atime>,
}

impl MountFlags {
    const PROPS: ZfsPropSet = MOUNT_PROPS.with(ZfsProp::Zoned).with(ZfsProp::Mountpoint);

    fn new(props: &ZfsProps, changed: ZfsPropSet) -> Self {
        let mut flags = Self {
            set: MountAttr::empty(),
            clear: MountAttr::empty(),
            atime: None,
        };
        for (prop, attr, set_when_on) in [
            (ZfsProp::Readonly, MountAttr::RDONLY, true),
            (ZfsProp::Exec, MountAttr::NOEXEC, false),
            (ZfsProp::Setuid, MountAttr::NOSUID, false),
            (ZfsProp::Devices, MountAttr::NODEV, false),
        ] {
            if changed.contains(prop) {
                if on(props, prop) == set_when_on {
                    flags.set |= attr;
                } else {
                    flags.clear |= attr;
                }
            }
        }
        if changed.contains(ZfsProp::Atime) || changed.contains(ZfsProp::Relatime) {
            flags.atime = Some(if !on(props, ZfsProp::Atime) {
                Atime::Noatime
            } else if on(props, ZfsProp::Relatime) {
                Atime::Relatime
            } else {
                Atime::Strictatime
            });
        }
        flags
    }

    fn setattr(self) -> MountSetattr<'static> {
        let attr = MountSetattr::new().set(self.set).clear(self.clear);
        match self.atime {
            Some(atime) => attr.atime(atime),
            None => attr,
        }
    }
}

/// The largest block of any pool (`SPA_MAXBLOCKSIZE`, `include/sys/fs/zfs.h`).
const SPA_MAXBLOCKSIZE: u64 = 1 << 24;
/// The most copies the kernel writes of an encrypted resource's blocks, since the third copy's place in a block
/// pointer holds the encryption's salt and IV (`dmu_write_policy`, `module/zfs/dmu.c`).
const ENCRYPTED_MAX_COPIES: u64 = 2;

/// Whether the changes ask for more copies than the kernel writes for an encrypted resource, which it would store
/// but not honour.
pub(crate) fn too_many_copies_if_encrypted(changes: &Changes) -> bool {
    matches!(changes.get(ZfsProp::Copies.name()), Some(&NewValue::Number(copies)) if copies > ENCRYPTED_MAX_COPIES)
}

/// The refusal of `copies=3` for an encrypted resource, in libzfs's words (`zfs_valid_proplist`,
/// `lib/libzfs/libzfs_dataset.c`).
pub(crate) fn copies_refused() -> Error {
    refused(
        ZfsProp::Copies.name(),
        PropertyRefusal::BadValue("must be at most 2, since encrypted datasets cannot have 3 copies"),
    )
}

/// The rules of a resource property's value that `zfs_valid_proplist` checks (`lib/libzfs/libzfs_dataset.c`), most
/// of which the kernel does not, so that it would store the value as given.
pub(crate) fn put_resource_value(
    changes: &mut Changes,
    name: &str,
    given: NewValue,
    known: fn(ZfsProp, NewValue) -> Result<NewValue, PropertyRefusal>,
) -> Result<(), Error> {
    let value = match ZfsProp::from_name(name) {
        Some(prop) => known(prop, given.clone()),
        None if is_user_name(name) => text_value(given.clone(), None),
        None => Err(PropertyRefusal::Unknown),
    }
    .map_err(|reason| refused(name, reason))?;
    changes.put_given::<ZfsProp>(name, value, &given);
    Ok(())
}

pub(crate) fn settable(prop: ZfsProp, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    encode(prop, value).and_then(|value| resource_rule(prop, value))
}

pub(crate) fn resource_rule(prop: ZfsProp, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    match (prop, &value) {
        (ZfsProp::Recordsize | ZfsProp::Volblocksize, NewValue::Number(n)) if *n < 512 || !n.is_power_of_two() => {
            Err(PropertyRefusal::BadValue("must be a power of two of at least 512"))
        }
        (ZfsProp::SpecialSmallBlocks, NewValue::Number(n)) if *n > SPA_MAXBLOCKSIZE => {
            Err(PropertyRefusal::BadValue("must be at most 16 MiB"))
        }
        (ZfsProp::Sharenfs, NewValue::Text(options)) if !share_value_valid(options, false) => Err(
            PropertyRefusal::BadValue("must be on, off or a list of the NFS options libshare takes"),
        ),
        (ZfsProp::Sharesmb, NewValue::Text(options)) if !share_value_valid(options, true) => {
            Err(PropertyRefusal::BadValue("must be on or off"))
        }
        (ZfsProp::Keylocation, NewValue::Text(location)) if !keylocation_valid(location) => Err(
            PropertyRefusal::BadValue("must be none, prompt, or a file:///, https:// or http:// URI"),
        ),
        (ZfsProp::Mlslabel, _) => Err(PropertyRefusal::BadValue("is not supported on Linux")),
        (ZfsProp::Mountpoint, NewValue::Text(path))
            if path != "none"
                && path != "legacy"
                && !(path.starts_with('/') && path.split('/').all(|part| part.len() < 256)) =>
        {
            Err(PropertyRefusal::BadValue(
                "must be none, legacy or an absolute path whose parts are shorter than 256 bytes",
            ))
        }
        _ => Ok(value),
    }
}

impl Zfs {
    /// Whether the resource is encrypted, from one `ZFS_IOC_OBJSET_STATS` with its properties, in which the kernel
    /// reports `encryption` only for an encrypted resource (`dsl_dataset_crypt_stats`, `module/zfs/dsl_crypt.c`).
    pub(crate) fn encrypted(&self, name: &str) -> Result<bool, Error> {
        let resource = self.resource(&ResourceArgs {
            name,
            props: ZfsPropSet::of(&[ZfsProp::Encryption]),
            ..ResourceArgs::default()
        })?;
        Ok(resource
            .props()
            .number(ZfsProp::Encryption)
            .is_some_and(|crypt| crypt != 0 && crypt != ZIO_CRYPT_OFF))
    }

    pub(crate) fn refuse_oversized_blocks(&self, pool: &str, changes: &Changes) -> Result<(), Error> {
        let sizes = [ZfsProp::Recordsize, ZfsProp::Volblocksize].map(|prop| match changes.get(prop.name()) {
            Some(&NewValue::Number(size)) => Some((prop, size)),
            _ => None,
        });
        if sizes.iter().all(Option::is_none) {
            return Ok(());
        }
        let largest = self.largest_block(pool)?;
        match sizes.into_iter().flatten().find(|&(_, size)| size > largest) {
            Some((prop, _)) => Err(refused(prop.name(), PropertyRefusal::BlockTooLarge { largest })),
            None => Ok(()),
        }
    }
}

/// Whether libzfs takes the `keylocation` (`zfs_prop_valid_keylocation`, `module/zcommon/zfs_prop.c`).
fn keylocation_valid(location: &str) -> bool {
    match location {
        "none" | "prompt" => true,
        _ => {
            (location.len() > 8 && (location.starts_with("file:///") || location.starts_with("https://")))
                || (location.len() > 7 && location.starts_with("http://"))
        }
    }
}

/// Snapshots take only user properties (`zfs_check_settable`, `module/zfs/zfs_ioctl.c`).
pub(crate) fn applies(name: &str, kind: ZfsType) -> Result<(), Error> {
    match ZfsProp::from_name(name) {
        Some(prop) if kind == ZfsType::Snapshot || !prop.desc().types.contains(kind.as_types()) => {
            Err(refused(name, PropertyRefusal::NotFor(kind)))
        }
        _ => Ok(()),
    }
}

impl Zfs {
    /// Sets the properties in `args` on a filesystem, volume or snapshot (`ZFS_IOC_SET_PROP`), after checking with
    /// `ZFS_IOC_OBJSET_STATS` that each applies to its kind. The kernel sets each property on its own, so when it
    /// cannot set some, it sets the others.
    ///
    /// A change to `atime`, `relatime`, `devices`, `exec`, `setuid` or `readonly` is carried to the flags of the
    /// filesystem's mount, as `zfs set` does with `mount_setattr` (`zfs_mount_setattr`,
    /// `lib/libzfs/os/linux/libzfs_mount_os.c`): its first mount in the mount table, or each of its mounts when its
    /// `mountpoint` is `legacy`. This happens even when the kernel did not set every property, for those it set. A
    /// mount covered by another mount at the same path cannot be reached and keeps its flags, and so do the mounts
    /// of resources that inherit the change, as with `zfs set`.
    ///
    /// With [`SetResourcePropertiesArgs::remount`], a new `mountpoint`, and `canmount=off` on a mounted filesystem,
    /// move the filesystem's mounts as `zfs set` moves them (`changelist_prefix` and `changelist_postfix`,
    /// `lib/libzfs/libzfs_changelist.c`). Before the property is set, each mount of the filesystem, and of each
    /// filesystem beneath it that takes its `mountpoint` from it, is unmounted, deepest mount point first, as
    /// [`Zfs::unmount_resource`] unmounts it. Once the property is set, each of them that was mounted is mounted
    /// again where its properties now say, as [`Zfs::mount_resource`] mounts it, a mount point before those beneath
    /// it, and so is each with `canmount=on` after a new `mountpoint`, but one that `zfs mount` would refuse is
    /// skipped. The old mount point directory of the filesystem goes first, if it is empty and the filesystem took
    /// its `mountpoint` from its parent or had the default. If the kernel sets nothing, what was unmounted is
    /// mounted again where it was, which `zfs set` does not do. Nothing is shared again, so a new `sharenfs` or
    /// `sharesmb` takes effect at the next share.
    ///
    /// A `volsize` that is the volume's size already is not sent, as truenas_pylibzfs does not send it, since the
    /// kernel refuses any `volsize` for a read-only volume with `EROFS` (`zvol_set_volsize`, `module/zfs/zvol.c`).
    /// A new `volsize` keeps a volume whose `refreservation` is what `auto` gives its size reserving what `auto`
    /// gives the new size, unless the reservation is given too, and `refreservation=auto` is worked out for the
    /// volume's new or current size, as `zfs set` does both (`zfs_add_synthetic_resv` and `zfs_fix_auto_resv`,
    /// `lib/libzfs/libzfs_dataset.c`). For them it reads the volume's properties with `ZFS_IOC_OBJSET_STATS` and the
    /// pool's vdevs with `ZFS_IOC_POOL_STATS`. When the kernel then sets the new size but refuses the reservation
    /// with `ENOSPC`, the old size is set again, and when it sets the reservation but refuses the size, the old
    /// reservation is put back, as `zfs set` does. The error returned is then the kernel's for the change.
    ///
    /// Once all of it is done, it logs `zfs update <resource> with properties: <JSON>` to the pool's history,
    /// without a `volsize` that was not sent.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for a property that does not apply to the resource, for a `recordsize` larger than
    /// the pool's largest block, which it reads with `ZFS_IOC_POOL_GET_PROPS` only when one is given, for
    /// `copies=3` on an encrypted resource, whose encryption it reads only then, and for `refreservation=auto` on
    /// anything but a volume, all before anything is set.
    /// [`Error::Ioctl`] with [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) naming each property the kernel
    /// did not set, such as `EPERM` for those the caller may not set. [`Error::Unmount`] for a mount that could not
    /// be unmounted before the property was set, with nothing set and what was unmounted mounted again where it
    /// was, where `zfs set` mounts each with `canmount=on` that was not mounted too. [`Error::NotMounted`] for the
    /// first filesystem that could not be mounted again once the property was set, after each was tried.
    /// [`Error::MountFlags`] when the kernel set the properties but a mount's flags could not be updated, such as
    /// `EPERM` without `CAP_SYS_ADMIN`. [`Error::HistoryNotLogged`] when all of it was done but the history line could
    /// not be logged.
    pub fn set_resource_properties(&self, args: &SetResourcePropertiesArgs<'_>) -> Result<(), Error> {
        let kind = self.resource_kind(args.resource)?;
        for name in args.changes.names() {
            applies(name, kind)?;
        }
        if too_many_copies_if_encrypted(&args.changes) && self.encrypted(args.resource)? {
            return Err(copies_refused());
        }
        self.refuse_oversized_blocks(pool_of(args.resource), &args.changes)?;
        let auto = auto_refreservation(&args.changes, kind)?;
        let mut sent = args.changes.clone();
        let reserved = match kind {
            ZfsType::Volume => self.reserve_for_volume(args.resource, auto, &mut sent)?,
            _ => None,
        };
        let props = sent.to_nvlist()?;
        let moving = match kind {
            ZfsType::Filesystem if args.remount => self.moving(args.resource, &args.changes)?,
            _ => None,
        };
        if let Some(list) = &moving {
            self.unmount_changelist(list, MntFlags::UMOUNT_NOFOLLOW)?;
        }
        let result = self.device().set_props(&SetPropsArgs {
            name: args.resource,
            props: &props,
            received: false,
        });
        if let (Err(e), Some(reserved)) = (&result, &reserved) {
            self.undo_volume_change(args.resource, reserved, e);
        }
        let failed: Option<&[(String, Errno)]> = match &result {
            Ok(()) => Some(&[]),
            Err(truenas_zfs_ioctl::Error::ItemsFailed { failed, .. }) => Some(failed),
            Err(_) => None,
        };
        let remounted = match &moving {
            Some(list) => {
                let property = list.property().name();
                let changed = failed.is_some_and(|failed| !failed.iter().any(|(name, _)| name == property));
                self.remount_changelist(list, changed)
            }
            None => Ok(()),
        };
        let Some(failed) = failed else {
            return Ok(result?);
        };
        let changed = args
            .changes
            .names()
            .filter(|name| !failed.iter().any(|(f, _)| f == name))
            .filter_map(ZfsProp::from_name)
            .collect::<ZfsPropSet>()
            .intersection(MOUNT_PROPS);
        let updated = self.update_mount_flags(args.resource, kind, changed);
        result?;
        remounted?;
        updated?;
        let volsize = ZfsProp::Volsize.name();
        let unsent = args.changes.get(volsize).is_some() && sent.get(volsize).is_none();
        self.log(|| {
            let mut changes = Cow::Borrowed(&args.changes);
            if unsent {
                changes.to_mut().remove(volsize);
            }
            match changes.is_empty() {
                true => format!("zfs update {}", args.resource),
                false => format!(
                    "zfs update {} with properties: {}",
                    args.resource,
                    changes.shown::<ZfsProp>()
                ),
            }
        })
    }

    /// Clears a property set on a filesystem, volume or snapshot, so that its value comes from `args.source`
    /// (`ZFS_IOC_INHERIT_PROP`), after checking with `ZFS_IOC_OBJSET_STATS` that it applies to its kind. A mount's
    /// flags follow as for [`Zfs::set_resource_properties`], a filesystem's `mountpoint` and `canmount` move its
    /// mounts as [`SetResourcePropertiesArgs::remount`] moves them for a new `mountpoint`, as `zfs inherit` moves
    /// them, and then it logs `zfs inherit [-S] <property> <resource>` to the pool's history.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for a property that is read-only, set only at creation, or does not apply to the
    /// resource, and for one that is not inherited unless `args.source` is [`InheritSource::Received`], as libzfs
    /// refuses them (`zfs_prop_inherit`, `lib/libzfs/libzfs_dataset.c`). `volsize` and `version` are refused even
    /// then, as the kernel refuses them (`zfs_ioc_inherit_prop`), and a user property with
    /// [`PropertyRefusal::TooLongToInherit`] unless the source is [`InheritSource::Received`]. [`Error::Unmount`],
    /// [`Error::NotMounted`], [`Error::MountFlags`] and [`Error::HistoryNotLogged`] as for
    /// [`Zfs::set_resource_properties`].
    pub fn inherit_resource_property(&self, args: &InheritResourcePropertyArgs<'_>) -> Result<(), Error> {
        let native = ZfsProp::from_name(args.property);
        let refusal = match native {
            Some(prop) if prop.desc().setonce() => Some(PropertyRefusal::CreationOnly),
            Some(prop) if prop.desc().readonly() => Some(PropertyRefusal::Readonly),
            Some(ZfsProp::Volsize | ZfsProp::Version) => Some(PropertyRefusal::NotInherited),
            Some(prop) if !prop.desc().inheritable() && args.source != InheritSource::Received => {
                Some(PropertyRefusal::NotInherited)
            }
            None if !is_user_name(args.property) => Some(PropertyRefusal::Unknown),
            None if args.source == InheritSource::Parent && !is_inheritable_user_name(args.property) => {
                Some(PropertyRefusal::TooLongToInherit)
            }
            _ => None,
        };
        if let Some(reason) = refusal {
            return Err(refused(args.property, reason));
        }
        let kind = self.resource_kind(args.resource)?;
        applies(args.property, kind)?;
        let moving = match (native, kind) {
            (Some(ZfsProp::Mountpoint), ZfsType::Filesystem) => Some(self.changelist(args.resource, true)?),
            (Some(ZfsProp::Canmount), ZfsType::Filesystem) => Some(self.changelist(args.resource, false)?),
            _ => None,
        };
        if let Some(list) = &moving {
            self.unmount_changelist(list, MntFlags::UMOUNT_NOFOLLOW)?;
        }
        let result = self.device().inherit_prop(&InheritPropArgs {
            name: args.resource,
            prop: args.property,
            received: args.source == InheritSource::Received,
        });
        let remounted = match &moving {
            Some(list) => self.remount_changelist(list, result.is_ok()),
            None => Ok(()),
        };
        result?;
        remounted?;
        let changed = native
            .map_or(ZfsPropSet::EMPTY, ZfsPropSet::from)
            .intersection(MOUNT_PROPS);
        self.update_mount_flags(args.resource, kind, changed)?;
        self.log(|| {
            let received = if args.source == InheritSource::Received {
                "-S "
            } else {
                ""
            };
            format!("zfs inherit {received}{} {}", args.property, args.resource)
        })
    }

    /// Drops from `sent` a `volsize` that is the volume's size already, adds the reservation that a new `volsize`
    /// keeps, or works out `refreservation=auto`, as `zfs_add_synthetic_resv` and `zfs_fix_auto_resv` do. A pool
    /// older than version 9 reserves with `reservation`, which takes no `auto`, so `auto` goes to the kernel as libzfs
    /// sends it.
    fn reserve_for_volume(&self, volume: &str, auto: bool, sent: &mut Changes) -> Result<Option<VolumeChange>, Error> {
        let given = match sent.get(ZfsProp::Volsize.name()) {
            Some(&NewValue::Number(size)) => Some(size),
            _ => None,
        };
        if !auto && given.is_none() {
            return Ok(None);
        }
        let found = self.resource(&ResourceArgs {
            name: volume,
            props: ZfsPropSet::of(&[
                ZfsProp::Volsize,
                ZfsProp::Volblocksize,
                ZfsProp::Refreservation,
                ZfsProp::Reservation,
            ]),
            altroot: Altroot::Known(None),
            ..ResourceArgs::default()
        })?;
        let props = found.props();
        let old_size = props.number(ZfsProp::Volsize).unwrap_or(0);
        let new_size = given.filter(|&size| size != old_size);
        if given.is_some() && new_size.is_none() {
            sent.remove(ZfsProp::Volsize.name());
            if !auto {
                return Ok(None);
            }
        }
        let block = props
            .number(ZfsProp::Volblocksize)
            .unwrap_or(ZfsProp::Volblocksize.desc().default_number);
        let config = self.pool_config_for(volume)?;
        let prop = reservation_prop(&config);
        let old = props.get(prop).cloned().unwrap_or(Prop {
            value: Value::Number(0),
            source: Source::Default,
        });
        let reservation = |size| auto_reservation(&config.vdev_tree.children, size, block);
        let mut added = false;
        if let Some(size) = new_size
            && reservation(old_size) == old.value.as_number().unwrap_or(0)
            && sent.get(prop.name()).is_none()
        {
            sent.put(prop.name(), NewValue::Number(reservation(size)));
            added = true;
        }
        if auto {
            let value = match prop {
                ZfsProp::Refreservation => {
                    added = true;
                    reservation(new_size.unwrap_or(old_size))
                }
                _ => u64::MAX,
            };
            sent.remove(ZfsProp::Refreservation.name());
            sent.put(ZfsProp::Refreservation.name(), NewValue::Number(value));
        }
        Ok(added.then_some(VolumeChange {
            prop,
            old_size: new_size.map(|_| old_size),
            old,
        }))
    }

    /// Undoes the half of a volume's change that the kernel made when it refused the other half, as
    /// `zfs_prop_set_list_flags` does.
    fn undo_volume_change(&self, volume: &str, change: &VolumeChange, error: &truenas_zfs_ioctl::Error) {
        let truenas_zfs_ioctl::Error::ItemsFailed { errno, failed, .. } = error else {
            return;
        };
        let failed = |prop: ZfsProp| failed.iter().any(|(name, _)| name == prop.name());
        let set = |prop: ZfsProp, value: u64| {
            let mut props = Changes::default();
            props.put(prop.name(), NewValue::Number(value));
            if let Ok(props) = props.to_nvlist() {
                let _ = self.device().set_props(&SetPropsArgs {
                    name: volume,
                    props: &props,
                    received: false,
                });
            }
        };
        if let (Errno::ENOSPC, Some(old_size)) = (*errno, change.old_size) {
            set(ZfsProp::Volsize, old_size);
        }
        if failed(ZfsProp::Volsize) && !failed(change.prop) {
            match (&change.old.source, change.old.value.as_number()) {
                (Source::Default | Source::Received, _) | (_, None) => {
                    let _ = self.device().inherit_prop(&InheritPropArgs {
                        name: volume,
                        prop: change.prop.name(),
                        received: true,
                    });
                }
                (_, Some(old)) => set(change.prop, old),
            }
        }
    }

    /// The changelist of a set that moves a filesystem's mounts, as `zfs_prop_set_list_flags` gathers one.
    fn moving(&self, resource: &str, changes: &Changes) -> Result<Option<Changelist>, Error> {
        if changes.get(ZfsProp::Mountpoint.name()).is_some() {
            return self.changelist(resource, true).map(Some);
        }
        if changes.get(ZfsProp::Canmount.name()) != Some(&NewValue::Number(0))
            || MountLookup::new(&self.mounts).point(resource)?.is_none()
        {
            return Ok(None);
        }
        self.changelist(resource, false).map(Some)
    }

    fn resource_kind(&self, name: &str) -> Result<ZfsType, Error> {
        Ok(self
            .resource(&ResourceArgs {
                name,
                ..ResourceArgs::default()
            })?
            .kind())
    }

    fn update_mount_flags(&self, resource: &str, kind: ZfsType, changed: ZfsPropSet) -> Result<(), Error> {
        if changed.is_empty() || kind != ZfsType::Filesystem {
            return Ok(());
        }
        let found = self.stored_resource(&ResourceArgs {
            name: resource,
            props: MountFlags::PROPS,
            altroot: Altroot::Known(None),
            ..ResourceArgs::default()
        })?;
        let props = found.props();
        if props.number(ZfsProp::Zoned).is_some_and(|zoned| zoned != 0) {
            return Ok(());
        }
        let mut mounts = MountLookup::new(&self.mounts).mounts_of([resource])?;
        if props.string(ZfsProp::Mountpoint) != Some("legacy") {
            mounts.truncate(1);
        }
        set_mount_flags(&mounts, &MountFlags::new(props, changed).setattr())
    }
}

#[derive(Debug)]
struct VolumeChange {
    prop: ZfsProp,
    old_size: Option<u64>,
    old: Prop,
}

#[cfg(test)]
pub(crate) mod tests;
