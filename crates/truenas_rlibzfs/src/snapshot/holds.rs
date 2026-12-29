// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashSet;
use std::os::fd::AsFd;

use truenas_zfs_ioctl::{CleanupFd, Errno, HoldArgs, ReleaseArgs};

use super::select::Snapshots;
use crate::error::Error;
use crate::resource::{ResourceRefusal, resource_refused};
use crate::zfs::Zfs;

/// The longest tag the kernel can store, plus one (`MAXNAMELEN` against `ZAP_MAXNAMELEN`).
pub(crate) const MAX_TAG: usize = 256;

/// What [`Zfs::hold_snapshots`] and [`Zfs::hold_snapshots_temporarily`] hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoldSnapshotsArgs<'a> {
    /// The snapshots.
    pub snapshots: Snapshots<'a>,
    /// The tag of each hold, which a snapshot holds once, and which is not empty and shorter than 256 bytes, or for a
    /// temporary hold shorter than 239.
    pub tag: &'a str,
}

/// What [`Zfs::release_holds`] releases.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReleaseHoldsArgs<'a> {
    /// The snapshots.
    pub snapshots: Snapshots<'a>,
    /// The tag of the holds, or `None` for every hold each snapshot has.
    pub tag: Option<&'a str>,
}

/// Holds placed by [`Zfs::hold_snapshots_temporarily`], which the kernel releases when this is dropped or the
/// process ends (`zfs_onexit`, `module/zfs/zfs_onexit.c`).
#[derive(Debug)]
pub struct TemporaryHolds {
    _cleanup: CleanupFd,
    skipped: Vec<String>,
}

impl TemporaryHolds {
    /// The snapshots that were not held because they do not exist.
    pub fn skipped(&self) -> &[String] {
        &self.skipped
    }
}

impl Zfs {
    /// Places a user hold with the tag on each snapshot, in one transaction group, all of them or none
    /// (`ZFS_IOC_HOLD`). A held snapshot cannot be destroyed until its holds are released, and a deferred destroy
    /// waits for them. A snapshot that does not exist is skipped, as the kernel skips it, so a tree's resources
    /// without the snapshot are skipped. Once some are held, it logs `zfs hold <tag> <snapshots>` to the pool's
    /// history, naming the snapshots as for [`Zfs::create_snapshots`], with the `-r` of a tree before the tag.
    ///
    /// Returns the snapshots skipped.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] with [`ResourceRefusal::TagTooLong`] for a tag of 256 bytes or more, and as for
    /// [`Zfs::destroy_snapshots`] for the names, before anything is sent. [`Error::Ioctl`] with
    /// [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) for a snapshot that already holds the tag (`EEXIST`),
    /// with none held, and `EINVAL` for an empty tag, `ENOTSUP` for a pool older than version 18, and `EPERM` without
    /// the permission. [`Error::HistoryNotLogged`] when the snapshots were held but the line could not be logged.
    pub fn hold_snapshots(&self, args: &HoldSnapshotsArgs<'_>) -> Result<Vec<String>, Error> {
        let (skipped, held) = self.hold(args, None)?;
        if held {
            self.log(|| tagged("zfs hold", args.tag, &args.snapshots))?;
        }
        Ok(skipped)
    }

    /// Places user holds as [`Zfs::hold_snapshots`] does, tied to a descriptor of `/dev/zfs` of their own, so that the
    /// kernel releases them when the [`TemporaryHolds`] is dropped or the process ends, as `zfs send` holds what it
    /// sends. The kernel stores such a hold with 17 more bytes, so the tag must be shorter than 239 bytes. Nothing is
    /// logged, as libzfs logs nothing for the holds of a send.
    ///
    /// # Errors
    ///
    /// Those of [`Zfs::hold_snapshots`], with `E2BIG` for a tag the kernel cannot store with its 17 bytes, and
    /// [`Error::Ioctl`] with [`Open`](truenas_zfs_ioctl::Error::Open) when `/dev/zfs` cannot be opened again.
    pub fn hold_snapshots_temporarily(&self, args: &HoldSnapshotsArgs<'_>) -> Result<TemporaryHolds, Error> {
        let cleanup = self.device().cleanup_fd()?;
        let (skipped, _) = self.hold(args, Some(&cleanup))?;
        Ok(TemporaryHolds {
            _cleanup: cleanup,
            skipped,
        })
    }

    fn hold(&self, args: &HoldSnapshotsArgs<'_>, cleanup: Option<&CleanupFd>) -> Result<(Vec<String>, bool), Error> {
        let names = self.snapshot_names(&args.snapshots)?;
        if args.tag.len() >= MAX_TAG {
            let first = names.first().map_or("", String::as_str);
            return Err(resource_refused(first, ResourceRefusal::TagTooLong));
        }
        let holds: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), args.tag)).collect();
        let skipped = self.device().hold(&HoldArgs {
            holds: &holds,
            cleanup: cleanup.map(AsFd::as_fd),
        })?;
        let held = skipped.len() < holds.len();
        Ok((skipped, held))
    }

    /// Releases user holds, in one transaction group (`ZFS_IOC_RELEASE`). A snapshot whose destroy was deferred is
    /// destroyed when its last hold goes. The holds of each snapshot are read first, one `ZFS_IOC_GET_HOLDS` each,
    /// as `zfs release` reads them, and nothing is released unless each snapshot named exists and has the tag, as
    /// truenas_pylibzfs refuses a release of a hold that does not exist. A tree, or every snapshot of a resource,
    /// passes over each snapshot that does not exist or lacks the tag, as `zfs release -r` does, unless none has it.
    /// Without a tag, every hold of each snapshot is released. A hold that another call releases between the read
    /// and the release is passed over. Once some are released, it logs `zfs release <tag> <snapshots>` to the pool's
    /// history, or `zfs release <snapshots>` without a tag, naming the snapshots as for [`Zfs::create_snapshots`],
    /// with the `-r` of a tree before the tag.
    ///
    /// # Errors
    ///
    /// As for [`Zfs::destroy_snapshots`] for the names, [`Error::Ioctl`] with `ENOENT` for a snapshot named that does
    /// not exist, and [`Error::ResourceRefused`] with [`ResourceRefusal::NoSuchHold`] for one that lacks the tag, or
    /// for a tree or resource none of whose snapshots has it, before anything is released. [`Error::Ioctl`] with
    /// [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) for a snapshot whose holds could not be released, with
    /// none released, and `EPERM` without the permission. [`Error::HistoryNotLogged`] when the holds were released
    /// but the line could not be logged.
    pub fn release_holds(&self, args: &ReleaseHoldsArgs<'_>) -> Result<(), Error> {
        let named = matches!(args.snapshots, Snapshots::Named(_));
        let mut releases: Vec<(String, Vec<String>)> = Vec::new();
        for name in self.snapshot_names(&args.snapshots)? {
            let holds = match self.snapshot_holds(&name) {
                Ok(holds) => holds,
                Err(e) if !named && e.errno() == Some(Errno::ENOENT) => continue,
                Err(e) => return Err(e),
            };
            let tags = match args.tag {
                Some(tag) if holds.contains_key(tag) => vec![tag.to_owned()],
                Some(tag) if named => {
                    return Err(resource_refused(&name, ResourceRefusal::NoSuchHold(tag.to_owned())));
                }
                Some(_) => continue,
                None => holds.into_keys().collect(),
            };
            if !tags.is_empty() {
                releases.push((name, tags));
            }
        }
        if releases.is_empty() {
            return match (args.tag, args.snapshots) {
                (Some(tag), Snapshots::Tree(tree)) => Err(resource_refused(
                    &format!("{}@{}", tree.resource, tree.name),
                    ResourceRefusal::NoSuchHold(tag.to_owned()),
                )),
                (Some(tag), Snapshots::All { resource, .. }) => {
                    Err(resource_refused(resource, ResourceRefusal::NoSuchHold(tag.to_owned())))
                }
                _ => Ok(()),
            };
        }
        let missing = self.release_tags(&releases)?;
        let gone: HashSet<&str> = missing.iter().map(String::as_str).collect();
        let released = releases.iter().any(|(snapshot, tags)| {
            !gone.contains(snapshot.as_str())
                && tags
                    .iter()
                    .any(|tag| !gone.contains(format!("{snapshot}#{tag}").as_str()))
        });
        if released {
            self.log(|| match args.tag {
                Some(tag) => tagged("zfs release", tag, &args.snapshots),
                None => format!("zfs release {}", args.snapshots.shown()),
            })?;
        }
        Ok(())
    }
}

impl Zfs {
    pub(crate) fn release_tags(&self, releases: &[(impl AsRef<str>, Vec<String>)]) -> Result<Vec<String>, Error> {
        let tag_refs: Vec<Vec<&str>> = releases
            .iter()
            .map(|(_, tags)| tags.iter().map(String::as_str).collect())
            .collect();
        let holds: Vec<(&str, &[&str])> = releases
            .iter()
            .zip(&tag_refs)
            .map(|((name, _), tags)| (name.as_ref(), tags.as_slice()))
            .collect();
        Ok(self.device().release(&ReleaseArgs { holds: &holds })?)
    }
}

fn tagged(command: &str, tag: &str, snapshots: &Snapshots<'_>) -> String {
    let shown = snapshots.shown();
    match shown.strip_prefix("-r ") {
        Some(rest) => format!("{command} -r {tag} {rest}"),
        None => format!("{command} {tag} {shown}"),
    }
}

#[cfg(test)]
mod tests;
