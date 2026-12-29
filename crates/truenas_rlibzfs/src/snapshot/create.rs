// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_zfs_ioctl::SnapshotArgs;

use super::select::NewSnapshots;
use crate::error::Error;
use crate::props::set::{Changes, is_user_name, refused, text_value};
use crate::props::{PropertyRefusal, ZfsProp};
use crate::resource::ZfsType;
use crate::zfs::Zfs;

/// What [`Zfs::create_snapshots`] takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CreateSnapshotsArgs<'a> {
    /// The new snapshots.
    pub snapshots: NewSnapshots<'a>,
    /// User properties to set on each new snapshot, by name and value. A name given twice takes its last value.
    pub user_props: &'a [(&'a str, &'a str)],
}

impl Zfs {
    /// Takes snapshots in one transaction group, all of them or none, with the user properties on each
    /// (`ZFS_IOC_SNAPSHOT`). The resources of a [`NewSnapshots::Tree`] are listed first, so one created meanwhile
    /// beneath the top of the tree gets no snapshot.
    ///
    /// Returns the full names of the snapshots taken. A tree whose every resource is excluded and an empty list take
    /// none, and then nothing is sent or logged. Once they are taken, it logs `zfs snapshot <snapshots>` to the
    /// pool's history, with the names given or `-r <resource>@<name>` and the resources excluded, and
    /// ` with user properties: <JSON>` after them when there are some.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] with [`ResourceRefusal::BadName`](crate::ResourceRefusal::BadName) for a name that
    /// libzfs would not give a new snapshot, [`ResourceRefusal::OtherPool`](crate::ResourceRefusal::OtherPool) for one
    /// outside the pool of the first, and [`ResourceRefusal::SameResource`](crate::ResourceRefusal::SameResource) for
    /// a second snapshot of one resource, which the kernel refuses with `EXDEV` alone, without saying which.
    /// [`Error::PropertyRefused`] for a property of ZFS, which a snapshot cannot be created with, another name that is
    /// not a user property's, or a value with a NUL byte. All of these come before anything is sent. [`Error::Ioctl`]
    /// with `ENOENT` when the top of a tree does not exist, and with
    /// [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) naming each snapshot the kernel could not take, such as
    /// `EEXIST` for a name that is taken and `ENOENT` for a resource that does not exist, with none taken, `E2BIG`
    /// for a value of 8 KiB or more, and `EPERM` without the permission. [`Error::HistoryNotLogged`] when the
    /// snapshots were taken but the line could not be logged.
    pub fn create_snapshots(&self, args: &CreateSnapshotsArgs<'_>) -> Result<Vec<String>, Error> {
        let mut props = Changes::default();
        for &(name, value) in args.user_props {
            let value = match ZfsProp::from_name(name) {
                Some(_) => Err(PropertyRefusal::NotFor(ZfsType::Snapshot)),
                None if is_user_name(name) => text_value(value, None),
                None => Err(PropertyRefusal::Unknown),
            }
            .map_err(|reason| refused(name, reason))?;
            props.put(name, value);
        }
        let names = self.new_snapshot_names(&args.snapshots)?;
        if names.is_empty() {
            return Ok(names);
        }
        let list = props.to_nvlist()?;
        let sent: Vec<&str> = names.iter().map(String::as_str).collect();
        self.device().snapshot(&SnapshotArgs {
            snapshots: &sent,
            props: (!list.is_empty()).then_some(&list),
        })?;
        self.log(|| {
            let shown = args.snapshots.shown();
            match props.is_empty() {
                true => format!("zfs snapshot {shown}"),
                false => format!(
                    "zfs snapshot {shown} with user properties: {}",
                    props.shown::<ZfsProp>()
                ),
            }
        })?;
        Ok(names)
    }
}

#[cfg(test)]
mod tests;
