// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashMap;

use truenas_zfs_ioctl::{DatasetListArgs, ObjsetMask, ObjsetType, SnapshotListArgs};

use crate::error::Error;
use crate::props::ZfsTypes;
use crate::resource::name::check_name;
use crate::resource::{ResourceRefusal, pool_of, resource_refused, untyped_receive};
use crate::zfs::Zfs;

/// A snapshot name in a tree of filesystems and volumes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotTree<'a> {
    /// The filesystem or volume at the top of the tree.
    pub resource: &'a str,
    /// The snapshot's name, which follows the `@`.
    pub name: &'a str,
    /// Filesystems and volumes left out of the tree with everything beneath them, by their full names.
    pub exclude: &'a [&'a str],
}

/// The snapshots that [`Zfs::create_snapshots`] takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewSnapshots<'a> {
    /// Each by its full name, all in one pool and at most one of each filesystem or volume.
    Named(&'a [&'a str]),
    /// The snapshot of the tree's name of each filesystem and volume in the tree, as `zfs snapshot -r` takes them.
    Tree(SnapshotTree<'a>),
}

impl Default for NewSnapshots<'_> {
    fn default() -> Self {
        Self::Named(&[])
    }
}

/// The snapshots that [`Zfs::destroy_snapshots`], [`Zfs::hold_snapshots`] and [`Zfs::release_holds`] act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Snapshots<'a> {
    /// Each by its full name, all in one pool.
    Named(&'a [&'a str]),
    /// The snapshot of the tree's name of each filesystem and volume in the tree that has one, as `zfs destroy -r`,
    /// `zfs hold -r` and `zfs release -r` find them.
    Tree(SnapshotTree<'a>),
    /// Every snapshot of a filesystem or volume, and with `recursive` of each filesystem and volume beneath it.
    All {
        /// The filesystem or volume.
        resource: &'a str,
        /// Whether the snapshots of everything beneath it are included.
        recursive: bool,
    },
}

impl Default for Snapshots<'_> {
    fn default() -> Self {
        Self::Named(&[])
    }
}

impl Snapshots<'_> {
    pub(crate) fn shown(&self) -> String {
        match self {
            Self::Named(names) => names.join(" "),
            Self::Tree(tree) => shown_tree(tree),
            Self::All { resource, recursive } => format!("{}{resource}@%", if *recursive { "-r " } else { "" }),
        }
    }
}

impl NewSnapshots<'_> {
    pub(crate) fn shown(&self) -> String {
        match self {
            Self::Named(names) => names.join(" "),
            Self::Tree(tree) => shown_tree(tree),
        }
    }
}

fn shown_tree(tree: &SnapshotTree<'_>) -> String {
    let mut line = format!("-r {}@{}", tree.resource, tree.name);
    if !tree.exclude.is_empty() {
        line.push_str(" excluding ");
        line.push_str(&tree.exclude.join(", "));
    }
    line
}

impl Zfs {
    pub(crate) fn new_snapshot_names(&self, snapshots: &NewSnapshots<'_>) -> Result<Vec<String>, Error> {
        let names = match snapshots {
            NewSnapshots::Named(names) => names.iter().map(|&name| name.to_owned()).collect(),
            NewSnapshots::Tree(tree) => self.tree_snapshots(tree)?,
        };
        check_names(&names, true)?;
        let mut taken: HashMap<&str, &str> = HashMap::new();
        for name in &names {
            let resource = name.split_once('@').map_or(name.as_str(), |(resource, _)| resource);
            if let Some(other) = taken.insert(resource, name) {
                return Err(resource_refused(name, ResourceRefusal::SameResource(other.to_owned())));
            }
        }
        Ok(names)
    }

    pub(crate) fn snapshot_names(&self, snapshots: &Snapshots<'_>) -> Result<Vec<String>, Error> {
        let names = match snapshots {
            Snapshots::Named(names) => names.iter().map(|&name| name.to_owned()).collect(),
            Snapshots::Tree(tree) => self.tree_snapshots(tree)?,
            Snapshots::All { resource, recursive } => {
                let mut names = Vec::new();
                for resource in self.tree(resource, *recursive, &[])? {
                    let list = self.device().snapshot_list(&SnapshotListArgs {
                        dataset: &resource,
                        want: ObjsetMask::empty(),
                        min_txg: None,
                        max_txg: None,
                    })?;
                    for snapshot in list {
                        names.push(snapshot?.name);
                    }
                }
                names
            }
        };
        check_names(&names, false)?;
        Ok(names)
    }

    fn tree_snapshots(&self, tree: &SnapshotTree<'_>) -> Result<Vec<String>, Error> {
        let full = format!("{}@{}", tree.resource, tree.name);
        check_name(&full, ZfsTypes::SNAPSHOT, false)?;
        Ok(self
            .tree(tree.resource, true, tree.exclude)?
            .into_iter()
            .map(|resource| format!("{resource}@{}", tree.name))
            .collect())
    }

    /// The filesystem or volume `top`, and with `recursive` each filesystem and volume beneath it, with each one before
    /// those beneath it. A resource that a receive has not yet given a kind is left out, as libzfs leaves it out of a
    /// walk.
    pub(crate) fn tree(&self, top: &str, recursive: bool, exclude: &[&str]) -> Result<Vec<String>, Error> {
        let types = ZfsTypes::FILESYSTEM.union(ZfsTypes::VOLUME);
        check_name(top, types, false)?;
        if exclude.contains(&top) {
            return Ok(Vec::new());
        }
        let top_kind = self.device().objset_stats(&truenas_zfs_ioctl::ObjsetStatsArgs {
            name: top,
            want: ObjsetMask::empty(),
        })?;
        let mut found = vec![(top.to_owned(), top_kind.stats.objset_type == ObjsetType::Volume)];
        let mut at = 0;
        while recursive && at < found.len() {
            let (parent, volume) = &found[at];
            at += 1;
            if *volume {
                continue;
            }
            let parent = parent.clone();
            for child in self.device().dataset_list(&DatasetListArgs {
                parent: &parent,
                want: ObjsetMask::empty(),
            })? {
                let child = child?;
                if untyped_receive(&child.stats) || exclude.contains(&child.name.as_str()) {
                    continue;
                }
                found.push((child.name, child.stats.objset_type == ObjsetType::Volume));
            }
        }
        Ok(found.into_iter().map(|(name, _)| name).collect())
    }
}

fn check_names(names: &[String], new: bool) -> Result<(), Error> {
    for name in names {
        check_name(name, ZfsTypes::SNAPSHOT, new)?;
    }
    if let Some(first) = names.first() {
        let pool = pool_of(first);
        if let Some(other) = names.iter().find(|name| pool_of(name) != pool) {
            return Err(resource_refused(other, ResourceRefusal::OtherPool(first.clone())));
        }
    }
    Ok(())
}
