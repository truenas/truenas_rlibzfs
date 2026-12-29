// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_zfs_ioctl::{CloneArgs, Ioc, ObjsetMask, ObjsetStatsArgs};

use super::create::{auto_refreservation, auto_reservation};
use super::mount::not_mounted;
use super::name::{check_name, check_new_name};
use super::set::{applies, copies_refused, put_resource_value, settable, too_many_copies_if_encrypted};
use super::{ResourceRefusal, ZfsType, kind_of, pool_of, resource_refused};
use crate::error::Error;
use crate::props::set::Changes;
use crate::props::{NewValue, PropertyRefusal, ZfsProp, ZfsTypes, prop_number};
use crate::zfs::Zfs;

/// What [`Zfs::clone_snapshot`] creates: a filesystem or volume from a snapshot, with the properties that
/// [`CloneSnapshotArgs::set`] took.
#[derive(Clone, Debug)]
pub struct CloneSnapshotArgs<'a> {
    /// The snapshot, by its full name.
    pub snapshot: &'a str,
    /// The clone's full name, in the snapshot's pool.
    pub target: &'a str,
    /// Whether the missing ancestors are created too, as for
    /// [`CreateResourceArgs::parents`](crate::CreateResourceArgs::parents).
    pub parents: bool,
    /// Whether a filesystem clone, and each ancestor [`CloneSnapshotArgs::parents`] creates, is mounted once it is
    /// created and logged, as `zfs clone` mounts them: only with `canmount=on`, and not at a `mountpoint` of `none`
    /// or `legacy`. A volume's clone is never mounted.
    pub mount: bool,
    changes: Changes,
}

impl<'a> CloneSnapshotArgs<'a> {
    /// A clone with no properties of its own yet and no missing ancestors created.
    pub fn new(snapshot: &'a str, target: &'a str) -> Self {
        Self {
            snapshot,
            target,
            parents: false,
            mount: false,
            changes: Changes::default(),
        }
    }

    /// Adds a property to set on the clone, as
    /// [`SetResourcePropertiesArgs::set`](crate::SetResourcePropertiesArgs::set) takes it, with `refreservation=auto`
    /// for the clone of a volume's snapshot.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] as for [`SetResourcePropertiesArgs::set`](crate::SetResourcePropertiesArgs::set),
    /// and for the properties of encryption, which a clone takes from its origin, as `zfs_crypto_clone_check`
    /// refuses them (`lib/libzfs/libzfs_crypto.c`).
    pub fn set(&mut self, property: impl AsRef<str>, value: impl Into<NewValue>) -> Result<&mut Self, Error> {
        put_resource_value(
            &mut self.changes,
            property.as_ref(),
            value.into(),
            |prop, given| match prop {
                ZfsProp::Encryption | ZfsProp::Keyformat | ZfsProp::Keylocation | ZfsProp::Pbkdf2Iters => {
                    Err(PropertyRefusal::BadValue("is the origin's for a clone"))
                }
                prop => settable(prop, given),
            },
        )?;
        Ok(self)
    }
}

impl Zfs {
    /// Clones a snapshot into a new filesystem or volume of the snapshot's kind with the properties in `args`
    /// (`ZFS_IOC_CLONE`), after the checks of `zfs_clone` that the kernel does not make
    /// (`lib/libzfs/libzfs_dataset.c`): that the name is one libzfs gives a new resource, that each property applies
    /// to the kind, and that the parent is a filesystem, as for [`Zfs::create_resource`]. The clone shares its
    /// origin's encryption root and key. A volume's `refreservation=auto` is worked out from the origin's `volsize`,
    /// or the one given, and its `volblocksize`, which the kernel lists for a volume's snapshot although the property
    /// is a volume's alone, as `zfs_fix_auto_resv` does it.
    ///
    /// It shares nothing, and mounts nothing but with [`CloneSnapshotArgs::mount`], as truenas_pylibzfs clones. Once
    /// the clone is created, it logs `zfs clone <snapshot> -> <clone>` to the pool's history, as truenas_pylibzfs
    /// words it, with ` with properties: <JSON>` after it when some were given and `-p ` before the snapshot for
    /// [`CloneSnapshotArgs::parents`], and then mounts it.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] for a name that is not a snapshot's, a clone's name that libzfs would not give a
    /// new resource of the kind ([`ResourceRefusal::BadName`]), a clone in another pool
    /// ([`ResourceRefusal::OtherPool`]), and as for [`Zfs::create_resource`] for the clone's place.
    /// [`Error::PropertyRefused`] for a property that does not apply to the kind, `refreservation=auto` for a
    /// filesystem, a `recordsize` larger than the pool's largest block, and `copies=3` for the clone of an encrypted
    /// snapshot. [`Error::NoSuchPool`] when there is no such pool. All of these come before anything is created.
    /// [`Error::Ioctl`] with `ENOENT` when the snapshot does not exist, with
    /// [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) naming each property the kernel could not set, with no
    /// clone left, and with `EPERM` without the permission. [`Error::NotMounted`] when the clone was created but
    /// could not be mounted. [`Error::HistoryNotLogged`] when the clone was created, and mounted if asked, but the
    /// line could not be logged.
    pub fn clone_snapshot(&self, args: &CloneSnapshotArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::ObjsetStats;
        check_name(args.snapshot, ZfsTypes::SNAPSHOT, false)?;
        let origin = self.device().objset_stats(&ObjsetStatsArgs {
            name: args.snapshot,
            want: ObjsetMask::empty(),
        })?;
        let Some(kind) = kind_of(ioc, args.snapshot, &origin.stats)?.1 else {
            return Err(Error::BadReply {
                ioc,
                what: "a snapshot of neither a filesystem nor a volume",
            });
        };
        check_new_name(args.target, kind.as_types())?;
        if pool_of(args.target) != pool_of(args.snapshot) {
            return Err(resource_refused(
                args.target,
                ResourceRefusal::OtherPool(args.snapshot.to_owned()),
            ));
        }
        for name in args.changes.names() {
            applies(name, kind)?;
        }
        let mut sent = args.changes.clone();
        let auto = auto_refreservation(&sent, kind)?;
        if !args.target.contains('/') {
            return Err(resource_refused(args.target, ResourceRefusal::IsPool));
        }
        self.refuse_oversized_blocks(pool_of(args.target), &sent)?;
        let Some((_, missing)) = self.placement(args.target, kind, args.parents)? else {
            return Ok(());
        };
        if too_many_copies_if_encrypted(&sent) && self.encrypted(args.snapshot)? {
            return Err(copies_refused());
        }
        if auto {
            let origin = self.device().objset_stats(&ObjsetStatsArgs {
                name: args.snapshot,
                want: ObjsetMask::PROPS,
            })?;
            let listed = |prop: ZfsProp| prop_number(origin.props.as_ref()?, prop.name());
            let size = match sent.get(ZfsProp::Volsize.name()) {
                Some(&NewValue::Number(size)) => Some(size),
                _ => listed(ZfsProp::Volsize),
            };
            let (Some(size), Some(block)) = (size, listed(ZfsProp::Volblocksize)) else {
                return Err(Error::BadReply {
                    ioc,
                    what: "a volume's snapshot without volsize or volblocksize",
                });
            };
            let config = self.pool_config_for(args.target)?;
            let reservation = auto_reservation(&config.vdev_tree.children, size, block);
            sent.put(ZfsProp::Refreservation.name(), NewValue::Number(reservation));
        }
        self.create_missing(&missing)?;
        let props = sent.to_nvlist()?;
        self.device().clone_snapshot(&CloneArgs {
            name: args.target,
            origin: args.snapshot,
            props: (!props.is_empty()).then_some(&props),
        })?;
        let logged = self.log(|| {
            let parents = if args.parents { "-p " } else { "" };
            match args.changes.is_empty() {
                true => format!("zfs clone {parents}{} -> {}", args.snapshot, args.target),
                false => format!(
                    "zfs clone {parents}{} -> {} with properties: {}",
                    args.snapshot,
                    args.target,
                    args.changes.shown::<ZfsProp>()
                ),
            }
        });
        if args.mount {
            self.mount_created(&missing).map_err(|e| not_mounted(args.target, e))?;
            if kind == ZfsType::Filesystem {
                self.mount_new(args.target).map_err(|e| not_mounted(args.target, e))?;
            }
        }
        logged
    }

    /// Promotes a clone (`ZFS_IOC_PROMOTE`), which takes over the snapshots of its origin up to the one it was
    /// cloned from, so that the origin becomes its clone. The kernel unmounts the origin's snapshots from
    /// `.zfs/snapshot` first. Once it is promoted, it logs `zfs promote <clone>` to the pool's history, as
    /// truenas_pylibzfs words it.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] with [`ResourceRefusal::BadName`] for a name that is not a filesystem's or a
    /// volume's, before anything is sent. [`Error::Ioctl`] with
    /// [`PromoteConflict`](truenas_zfs_ioctl::Error::PromoteConflict) naming a snapshot of the clone that has the
    /// name of one it would take over, `EINVAL` for a resource that is not a clone, `ENOENT` when it does not exist,
    /// and `EPERM` without the permission. [`Error::HistoryNotLogged`] when the clone was promoted but the line could
    /// not be logged.
    pub fn promote_clone(&self, clone: &str) -> Result<(), Error> {
        check_name(clone, ZfsTypes::FILESYSTEM.union(ZfsTypes::VOLUME), false)?;
        self.device().promote(clone)?;
        self.log(|| format!("zfs promote {clone}"))
    }
}

#[cfg(test)]
mod tests;
