// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::ioc::Ioc;

/// What [`ZfsDevice::snapshot`] takes.
#[derive(Clone, Copy, Debug, Default)]
pub struct SnapshotArgs<'a> {
    /// The full names of the snapshots, at most one of each dataset, all in one pool.
    pub snapshots: &'a [&'a str],
    /// User properties, with string values, to set on each snapshot.
    pub props: Option<&'a NvList>,
}

/// What [`ZfsDevice::destroy_snapshots`] destroys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DestroySnapshotsArgs<'a> {
    /// The full names of the snapshots, all in one pool.
    pub snapshots: &'a [&'a str],
    /// Whether to mark a snapshot with holds or clones to be destroyed once the last of them goes, as
    /// `zfs destroy -d` does, rather than fail.
    pub defer: bool,
}

pub(crate) fn pool_of(name: &str) -> &str {
    &name[..name.find(['/', '@', '#']).unwrap_or(name.len())]
}

pub(crate) fn name_set(names: &[&str]) -> Result<NvList, Error> {
    let mut set = NvList::new();
    for &name in names {
        set.push(name, NvValue::Boolean)
            .map_err(|_| Error::BadName(name.to_owned()))?;
    }
    Ok(set)
}

impl ZfsDevice {
    /// Takes snapshots in one transaction group, all of them or none (`ZFS_IOC_SNAPSHOT`; `dsl_dataset_snapshot`,
    /// `module/zfs/dsl_dataset.c`), with `props` set on each. An empty list takes nothing and sends nothing.
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] with each snapshot that could not be taken, such as `EEXIST` for a name that is taken
    /// and `ENOENT` for a dataset that does not exist, with none taken. [`Error::Failed`] with `EXDEV` for names in
    /// more than one pool or two snapshots of one dataset, `EINVAL` for a name without `@` or a property that is
    /// not a user property, and `EPERM` without the permission.
    pub fn snapshot(&self, args: &SnapshotArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::Snapshot;
        let Some(first) = args.snapshots.first() else {
            return Ok(());
        };
        let mut list = NvList::new();
        list.push("snaps", NvValue::Nvlist(name_set(args.snapshots)?))
            .expect("a short name");
        if let Some(props) = args.props {
            list.push("props", NvValue::Nvlist(props.clone()))
                .expect("a short name");
        }
        self.kernel.new_style(ioc, pool_of(first), &list).map(drop)
    }

    /// Destroys snapshots in one transaction group, all of them or none, skipping those that do not exist
    /// (`ZFS_IOC_DESTROY_SNAPS`; `dsl_destroy_snapshots_nvl`, `module/zfs/dsl_destroy.c`). The kernel unmounts each
    /// from `.zfs/snapshot` first. An empty list destroys nothing and sends nothing.
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] with each snapshot that could not be destroyed, such as `EBUSY` for a held one and
    /// `EEXIST` for one with clones, with none destroyed. [`Error::Failed`] with `EXDEV` for names in more than one
    /// pool and `EPERM` without the permission.
    pub fn destroy_snapshots(&self, args: &DestroySnapshotsArgs<'_>) -> Result<(), Error> {
        let ioc = Ioc::DestroySnaps;
        let Some(first) = args.snapshots.first() else {
            return Ok(());
        };
        let mut list = NvList::new();
        list.push("snaps", NvValue::Nvlist(name_set(args.snapshots)?))
            .expect("a short name");
        if args.defer {
            list.push("defer", NvValue::Boolean).expect("a short name");
        }
        self.kernel.new_style(ioc, pool_of(first), &list).map(drop)
    }
}

#[cfg(test)]
mod tests;
