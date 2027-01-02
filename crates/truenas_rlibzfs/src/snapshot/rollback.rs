// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::{
    DestroyBookmarksArgs, DestroySnapshotsArgs, ObjsetMask, ObjsetStatsArgs, ObjsetType, RollbackArgs, SetPropsArgs,
    SnapshotListArgs,
};

use crate::error::Error;
use crate::pool::altroot::Altroot;
use crate::props::{ZfsProp, ZfsPropSet, ZfsTypes};
use crate::resource::ResourceArgs;
use crate::resource::create::reservation_prop;
use crate::resource::destroy::DoomedArgs;
use crate::resource::name::check_name;
use crate::zfs::Zfs;

/// What [`Zfs::rollback_resource`] rolls back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RollbackResourceArgs<'a> {
    /// The snapshot to roll its filesystem or volume back to, by its full name.
    pub snapshot: &'a str,
    /// Whether the snapshots and bookmarks newer than it are destroyed first, as `zfs rollback -r` destroys them,
    /// rather than fail the call.
    pub destroy_newer: bool,
    /// Whether the clones of the newer snapshots are destroyed too, each with what is beneath it, its snapshots and
    /// their clones, as `zfs rollback -R` destroys them. It implies [`RollbackResourceArgs::destroy_newer`].
    pub destroy_clones: bool,
    /// Whether each mount of the snapshots and clones that go is unmounted first, wherever it is in the caller's mount
    /// namespace, as `zfs rollback -R` unmounts the clones. Without it only the mounts of the snapshots in
    /// `.zfs/snapshot` are.
    pub unmount: bool,
}

impl Zfs {
    /// Rolls a filesystem or volume back to a snapshot (`ZFS_IOC_ROLLBACK`), which must be its latest, and which no
    /// bookmark may be newer than. A mounted filesystem or an open volume is suspended for the rollback and resumed
    /// after it (`zfs_ioc_rollback`, `module/zfs/zfs_ioctl.c`).
    ///
    /// With [`RollbackResourceArgs::destroy_newer`], the newer snapshots are listed and destroyed in one
    /// `ZFS_IOC_DESTROY_SNAPS`, then the newer bookmarks in one `ZFS_IOC_DESTROY_BOOKMARKS`, and those destroyed stay
    /// destroyed when the rollback fails. A snapshot taken meanwhile fails the rollback with `EEXIST`. With
    /// [`RollbackResourceArgs::destroy_clones`], the clones of the newer snapshots go before them, as
    /// [`Zfs::destroy_resource`] destroys a tree with its clones, in one channel program that needs root, and when
    /// any of them is left nothing more is destroyed. Without [`RollbackResourceArgs::unmount`] a mount of any of them,
    /// or of a newer snapshot outside `.zfs/snapshot`, then refuses the call. Once it is rolled back, it logs
    /// `zfs rollback <resource> -> <snapshot>` to the pool's history, as truenas_pylibzfs words it, with `-r ` before
    /// the resource for `destroy_newer` and `-R ` for `destroy_clones`.
    ///
    /// It reads the snapshot with `ZFS_IOC_OBJSET_STATS` first, without its properties. A volume that reserved its
    /// whole size, by `refreservation` or by `reservation` on a pool older than version 9, reserves the size it has
    /// after the rollback, as `zfs_rollback` carries it (`lib/libzfs/libzfs_dataset.c`), for which it reads the
    /// volume's properties before and after, and the pool's version with `ZFS_IOC_POOL_STATS` only when one of them
    /// is its size.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] with [`ResourceRefusal::BadName`](crate::ResourceRefusal::BadName) for a name that is
    /// not a snapshot's, before anything is sent, and with
    /// [`ResourceRefusal::Mounted`](crate::ResourceRefusal::Mounted) for a mount that refuses the call, before anything
    /// is changed. [`Error::Ioctl`] with `ENOENT` when the snapshot does not exist, `EEXIST` when snapshots or
    /// bookmarks are newer than it, with [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) naming each newer
    /// snapshot or bookmark that could not be destroyed, such as `EBUSY` for a held or mounted snapshot and `EEXIST`
    /// for one with clones, `EAGAIN` for a snapshot taken in the open transaction group, and `EPERM` without the
    /// permission. [`Error::NotDestroyed`] with what of the clones is left, with no snapshot destroyed.
    /// [`Error::Ioctl`] from `ZFS_IOC_SET_PROP` when the volume was rolled back but its new reservation could not be
    /// set, with nothing logged. [`Error::HistoryNotLogged`] when the resource was rolled back but the line could not
    /// be logged.
    pub fn rollback_resource(&self, args: &RollbackResourceArgs<'_>) -> Result<(), Error> {
        check_name(args.snapshot, ZfsTypes::SNAPSHOT, false)?;
        let (resource, _) = args.snapshot.split_once('@').expect("a snapshot's name");
        let target = self.device().objset_stats(&ObjsetStatsArgs {
            name: args.snapshot,
            want: ObjsetMask::empty(),
        })?;
        if args.destroy_newer || args.destroy_clones {
            let txg = target.stats.creation_txg;
            let mut snapshots = Vec::new();
            for snapshot in self.device().snapshot_list(&SnapshotListArgs {
                dataset: resource,
                want: ObjsetMask::empty(),
                min_txg: Some(txg + 1),
                max_txg: None,
            })? {
                snapshots.push(snapshot?.name);
            }
            if args.destroy_clones || args.unmount {
                let clones = match args.destroy_clones {
                    true => self.clone_trees(&snapshots)?,
                    false => Vec::new(),
                };
                self.destroy_doomed(&DoomedArgs {
                    resource: args.snapshot,
                    doomed: &clones,
                    snapshots: &snapshots,
                    unmount: args.unmount,
                    ..DoomedArgs::default()
                })?;
            }
            let sent: Vec<&str> = snapshots.iter().map(String::as_str).collect();
            self.device().destroy_snapshots(&DestroySnapshotsArgs {
                snapshots: &sent,
                defer: false,
            })?;
            let bookmarks: Vec<String> = self
                .bookmark_numbers(resource, "createtxg")?
                .into_iter()
                .filter(|&(_, createtxg)| createtxg > txg)
                .map(|(name, _)| name)
                .collect();
            let sent: Vec<&str> = bookmarks.iter().map(String::as_str).collect();
            self.device()
                .destroy_bookmarks(&DestroyBookmarksArgs { bookmarks: &sent })?;
        }
        let reserved = match target.stats.objset_type {
            ObjsetType::Volume => self.whole_reservation(resource)?,
            _ => None,
        };
        self.device().rollback(&RollbackArgs {
            dataset: resource,
            target: Some(args.snapshot),
        })?;
        if let Some((prop, old_size)) = reserved {
            let new_size = self.volume_props(resource, &[ZfsProp::Volsize])?.0;
            if new_size != old_size {
                let mut props = NvList::new();
                props.push(prop.name(), new_size).expect("a short name");
                self.device().set_props(&SetPropsArgs {
                    name: resource,
                    props: &props,
                    received: false,
                })?;
            }
        }
        self.log(|| {
            let recursive = match (args.destroy_clones, args.destroy_newer) {
                (true, _) => "-R ",
                (false, true) => "-r ",
                (false, false) => "",
            };
            format!("zfs rollback {recursive}{resource} -> {}", args.snapshot)
        })
    }

    /// The property by which a volume reserves its whole size (`zfs_which_resv_prop`, `lib/libzfs/libzfs_dataset.c`).
    fn whole_reservation(&self, volume: &str) -> Result<Option<(ZfsProp, u64)>, Error> {
        let (size, [refreservation, reservation]) =
            self.volume_props(volume, &[ZfsProp::Refreservation, ZfsProp::Reservation])?;
        if refreservation != size && reservation != size {
            return Ok(None);
        }
        let prop = reservation_prop(&self.pool_config_for(volume)?);
        let reserved = match prop {
            ZfsProp::Refreservation => refreservation,
            _ => reservation,
        };
        Ok((reserved == size).then_some((prop, size)))
    }

    fn volume_props<const N: usize>(&self, volume: &str, props: &[ZfsProp; N]) -> Result<(u64, [u64; N]), Error> {
        let found = self.resource(&ResourceArgs {
            name: volume,
            props: ZfsPropSet::of(props).union(ZfsPropSet::of(&[ZfsProp::Volsize])),
            altroot: Altroot::Known(None),
            ..ResourceArgs::default()
        })?;
        let number = |prop| found.props().number(prop).unwrap_or(0);
        Ok((number(ZfsProp::Volsize), props.map(number)))
    }
}

#[cfg(test)]
mod tests;
