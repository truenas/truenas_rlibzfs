// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashSet;

use truenas_ros::mount::MntFlags;

use super::{
    Asked, CANMOUNT_ON, MountResourceArgs, Planned, Read, mount_read, not_mounted, plan, remove_mount_point, unmount,
    unmount_order,
};
use crate::error::Error;
use crate::props::{Source, Value, ZfsProp};
use crate::resource::mounts::MountLookup;
use crate::zfs::Zfs;

/// The filesystems that a change of `mountpoint` or `canmount`, or a rename, moves, as `changelist_gather`
/// (`lib/libzfs/libzfs_changelist.c`) gathers them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Changelist {
    filesystems: Vec<(String, bool)>,
    mountpoint: bool,
    /// The mount points removed once the change is made, as `remove_mountpoint` removes them. A change of a property
    /// removes the resource's own, and a rename removes each one of the tree, as `changelist_rename` does.
    old_points: Vec<String>,
    pool_readonly: bool,
    altroot: Option<String>,
}

impl Changelist {
    pub(crate) fn renamed(&self, from: &str, to: &str) -> Self {
        let filesystems = self
            .filesystems
            .iter()
            .map(|(name, mounted)| {
                let name = name
                    .strip_prefix(from)
                    .map_or_else(|| name.clone(), |rest| format!("{to}{rest}"));
                (name, *mounted)
            })
            .collect();
        Self {
            filesystems,
            mountpoint: self.mountpoint,
            old_points: self.old_points.clone(),
            pool_readonly: self.pool_readonly,
            altroot: self.altroot.clone(),
        }
    }

    pub(crate) fn mounted_always(mut self) -> Self {
        for (_, mounted) in &mut self.filesystems {
            *mounted = true;
        }
        self
    }

    pub(crate) fn without(&self, name: &str) -> Self {
        let mut list = self.clone();
        list.filesystems.retain(|(fs, _)| fs != name);
        list
    }

    pub(crate) fn property(&self) -> ZfsProp {
        if self.mountpoint {
            ZfsProp::Mountpoint
        } else {
            ZfsProp::Canmount
        }
    }
}

/// `reads` hold the resource and then the filesystems beneath it, a parent before its children.
fn moved(reads: &[Read]) -> Vec<&Read> {
    let mut names: HashSet<&str> = HashSet::new();
    let mut moved = Vec::new();
    for (at, read) in reads.iter().enumerate() {
        let parent = read.name.rsplit_once('/').map(|(parent, _)| parent);
        let source = read.props.get(ZfsProp::Mountpoint).map(|prop| &prop.source);
        let inherits = matches!(source, Some(Source::Default | Source::Inherited(_)));
        if at == 0 || inherits && parent.is_some_and(|parent| names.contains(parent)) {
            names.insert(&read.name);
            moved.push(read);
        }
    }
    moved
}

pub(super) fn old_point(read: &Read) -> Option<String> {
    let prop = read.props.get(ZfsProp::Mountpoint)?;
    let Value::String(point) = &prop.value else {
        return None;
    };
    let canmount = read.props.number(ZfsProp::Canmount).unwrap_or(CANMOUNT_ON);
    let mountable = point.starts_with('/') && canmount != 0 && !read.redacted;
    let taken = matches!(prop.source, Source::Default | Source::Inherited(_));
    (mountable && taken).then(|| point.clone())
}

fn again(read: &Read, was_mounted: bool, mountpoint: bool, changed: bool, pool_readonly: bool) -> Option<Planned> {
    let canmount = read.props.number(ZfsProp::Canmount).unwrap_or(CANMOUNT_ON);
    if !was_mounted && !(changed && mountpoint && canmount == CANMOUNT_ON) {
        return None;
    }
    let args = MountResourceArgs {
        resource: &read.name,
        ..MountResourceArgs::default()
    };
    plan(read, &args, pool_readonly, Asked::Again).ok().flatten()
}

impl Zfs {
    pub(crate) fn changelist(&self, resource: &str, mountpoint: bool) -> Result<Changelist, Error> {
        self.gather(resource, mountpoint, false).map(|(list, _)| list)
    }

    /// The changelist of a rename of the filesystem `resource`, or `None` when its `mountpoint` is `none` or
    /// `legacy`, whose mounts `zfs_rename` leaves where they are.
    pub(crate) fn rename_changelist(&self, resource: &str) -> Result<Option<Changelist>, Error> {
        let (list, unmoved) = self.gather(resource, false, true)?;
        Ok((!unmoved).then_some(list))
    }

    pub(crate) fn name_changelist(&self, resource: &str) -> Result<Changelist, Error> {
        self.gather(resource, false, true).map(|(list, _)| list)
    }

    fn gather(&self, resource: &str, mountpoint: bool, rename: bool) -> Result<(Changelist, bool), Error> {
        let (altroot, pool_readonly) = self.mount_pool(resource)?;
        let mut reads = vec![self.read_for_mount(resource, altroot.as_deref())?];
        for child in self.filesystems_beneath(resource)? {
            reads.push(mount_read(
                &child.name,
                &child.stats,
                child.props.as_ref(),
                altroot.as_deref(),
            )?);
        }
        let mut lookup = MountLookup::new(&self.mounts);
        let mut filesystems = Vec::new();
        let gathered = if rename { reads.iter().collect() } else { moved(&reads) };
        for read in gathered {
            filesystems.push((read.name.clone(), lookup.point(&read.name)?.is_some()));
        }
        let unmoved = matches!(reads[0].props.string(ZfsProp::Mountpoint), Some("none" | "legacy"));
        let mut old_points: Vec<String> = match rename {
            true => reads.iter().filter_map(old_point).collect(),
            false => old_point(&reads[0]).into_iter().collect(),
        };
        old_points.sort_by(|a, b| b.cmp(a));
        let list = Changelist {
            filesystems,
            mountpoint,
            old_points,
            pool_readonly,
            altroot,
        };
        Ok((list, unmoved))
    }

    /// Unmounts each mount of the changelist's filesystems that are mounted, as `changelist_prefix` does.
    pub(crate) fn unmount_changelist(&self, list: &Changelist, flags: MntFlags) -> Result<(), Error> {
        let mounted = list.filesystems.iter().filter(|(_, mounted)| *mounted);
        let mut mounts = MountLookup::new(&self.mounts).mounts_of(mounted.map(|(name, _)| name.as_str()))?;
        unmount_order(&mut mounts);
        for mount in &mounts {
            if let Err(e) = unmount(mount, flags) {
                let _ = self.remount_changelist(list, false);
                return Err(e);
            }
        }
        Ok(())
    }

    /// Mounts again each of the changelist's filesystems that was mounted and is not, and after a change of
    /// `mountpoint` each with `canmount=on`, as `changelist_postfix` does.
    pub(crate) fn remount_changelist(&self, list: &Changelist, changed: bool) -> Result<(), Error> {
        self.remount_each(list, changed).into_iter().next().map_or(Ok(()), Err)
    }

    pub(crate) fn remount_each(&self, list: &Changelist, changed: bool) -> Vec<Error> {
        if changed {
            for point in &list.old_points {
                remove_mount_point(point, false);
            }
        }
        let mut failed = Vec::new();
        let mut planned = Vec::new();
        let moved = changed && list.mountpoint;
        for (name, was_mounted) in list.filesystems.iter().filter(|(_, mounted)| *mounted || moved) {
            match self.read_for_mount(name, list.altroot.as_deref()) {
                Ok(read) => planned.extend(again(&read, *was_mounted, list.mountpoint, changed, list.pool_readonly)),
                Err(e) => failed.push(not_mounted(name, e)),
            }
        }
        failed.extend(self.mount_in_order(planned));
        failed
    }
}

#[cfg(test)]
mod tests;
