// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_ros::mount::MntFlags;
use truenas_zfs_ioctl::{DestroySnapshotsArgs as RawDestroySnapshotsArgs, Errno};

use super::select::Snapshots;
use crate::error::Error;
use crate::zfs::Zfs;

/// What [`Zfs::destroy_snapshots`] destroys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DestroySnapshotsArgs<'a> {
    /// The snapshots.
    pub snapshots: Snapshots<'a>,
    /// Whether a snapshot with holds or clones is marked to be destroyed once the last of them goes, as
    /// `zfs destroy -d` does, rather than fail the call.
    pub defer: bool,
    /// Whether the holds of each snapshot are released first, and with [`DestroySnapshotsArgs::clones`] those of
    /// each snapshot of the clones.
    pub release_holds: bool,
    /// Whether the clones of each snapshot are destroyed first, wherever they are, each with what is beneath it, its
    /// snapshots and their clones, as `zfs destroy -R` destroys them.
    pub clones: bool,
    /// Whether each snapshot that can be destroyed is, though others cannot, in a channel program of this crate's
    /// that needs root, rather than all of them or none in one ioctl that a delegated permission is enough for.
    pub independently: bool,
}

impl Zfs {
    /// Destroys snapshots in one transaction group, all of them or none (`ZFS_IOC_DESTROY_SNAPS`), unmounting each
    /// from `.zfs/snapshot` first, as the kernel does. The kernel skips a snapshot that does not exist, so a tree's
    /// resources without the snapshot are skipped, and a call succeeds when none of its snapshots exists. An empty list
    /// sends and logs nothing. With [`DestroySnapshotsArgs::release_holds`], the holds each snapshot has are read, one
    /// `ZFS_IOC_GET_HOLDS` each, and released in one `ZFS_IOC_RELEASE` first, and they stay released when the destroy
    /// fails. A delegated `destroy` permission is enough for the snapshots, and `release` for their holds.
    ///
    /// With [`DestroySnapshotsArgs::clones`], the clones go first, as [`Zfs::destroy_resource`] destroys a tree with
    /// its clones, in one channel program that needs root. When any of them is left, no snapshot is destroyed, since
    /// the kernel would refuse the snapshot it is a clone of, and with it the rest.
    ///
    /// With [`DestroySnapshotsArgs::independently`], each snapshot is read with its properties first, and the
    /// snapshots go in the same channel program as their clones, after them, each on its own: those that can go do,
    /// and the program goes on past those that cannot. A snapshot with a clone that is left fails with `EEXIST`. When
    /// none of the snapshots exists, nothing is destroyed or logged.
    ///
    /// Once the snapshots are destroyed, it logs `zfs destroy <snapshots>` to the pool's history, with `-R ` before
    /// them when the clones went too and `-d ` for a deferred destroy, naming them as for [`Zfs::create_snapshots`].
    /// The names given are all in the line, whether the snapshots existed or not, except with
    /// [`DestroySnapshotsArgs::independently`], which leaves out those that did not.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] with [`ResourceRefusal::BadName`](crate::ResourceRefusal::BadName) for a name that is
    /// not a snapshot's and [`ResourceRefusal::OtherPool`](crate::ResourceRefusal::OtherPool) for one outside the pool
    /// of the first, before anything is sent. [`Error::Ioctl`] with `ENOENT` when the top of a tree or the resource of
    /// [`Snapshots::All`] or the pool does not exist, with [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed)
    /// naming each snapshot the kernel could not destroy, such as `EBUSY` for a held one and `EEXIST` for one with
    /// clones, with none destroyed, and with `EPERM` without the permission. [`Error::NotDestroyed`] with what of the
    /// clones is left, with no snapshot destroyed, or with [`DestroySnapshotsArgs::independently`] with each snapshot
    /// and clone that is left, with the tags of each held snapshot, once the rest is destroyed. Nothing is logged then.
    /// [`Error::HistoryNotLogged`] when the snapshots were destroyed but the line could not be logged.
    pub fn destroy_snapshots(&self, args: &DestroySnapshotsArgs<'_>) -> Result<(), Error> {
        let names = self.snapshot_names(&args.snapshots)?;
        if args.independently {
            return self.destroy_each_snapshot(args, &names);
        }
        if names.is_empty() {
            return Ok(());
        }
        if args.clones {
            let doomed = self.clone_trees(&names)?;
            let failed = self.destroy_doomed(&doomed, args.release_holds, false, MntFlags::UMOUNT_NOFOLLOW)?;
            if !failed.is_empty() {
                return Err(self.not_destroyed(&args.snapshots.shown(), &doomed, &failed));
            }
        }
        if args.release_holds {
            self.release_every_hold(&names)?;
        }
        let sent: Vec<&str> = names.iter().map(String::as_str).collect();
        self.device().destroy_snapshots(&RawDestroySnapshotsArgs {
            snapshots: &sent,
            defer: args.defer,
        })?;
        self.log_destroy(args, &sent)
    }

    fn destroy_each_snapshot(&self, args: &DestroySnapshotsArgs<'_>, names: &[String]) -> Result<(), Error> {
        let (mut doomed, own) = self.snapshot_trees(names, args.clones)?;
        if own.is_empty() {
            return Ok(());
        }
        let sent: Vec<String> = own.iter().map(|doomed| doomed.name().to_owned()).collect();
        doomed.extend(own);
        let failed = self.destroy_doomed(&doomed, args.release_holds, args.defer, MntFlags::UMOUNT_NOFOLLOW)?;
        if !failed.is_empty() {
            return Err(self.not_destroyed(&args.snapshots.shown(), &doomed, &failed));
        }
        self.log_destroy(args, &sent.iter().map(String::as_str).collect::<Vec<_>>())
    }

    fn log_destroy(&self, args: &DestroySnapshotsArgs<'_>, sent: &[&str]) -> Result<(), Error> {
        self.log(|| {
            let clones = if args.clones { "-R " } else { "" };
            let defer = if args.defer { "-d " } else { "" };
            let shown = match args.snapshots {
                Snapshots::Named(_) => sent.join(" "),
                _ => args.snapshots.shown(),
            };
            format!("zfs destroy {clones}{defer}{shown}")
        })
    }

    pub(crate) fn release_every_hold(&self, names: &[String]) -> Result<(), Error> {
        let mut tags: Vec<(&str, Vec<String>)> = Vec::new();
        for name in names {
            match self.snapshot_holds(name) {
                Ok(holds) if !holds.is_empty() => tags.push((name, holds.into_keys().collect())),
                Ok(_) => {}
                Err(e) if e.errno() == Some(Errno::ENOENT) => {}
                Err(e) => return Err(e),
            }
        }
        self.release_tags(&tags)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
