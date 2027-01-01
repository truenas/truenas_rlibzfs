// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Taking, holding, renaming and destroying snapshots, and rolling back to one.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{
    CreateSnapshotsArgs, DestroySnapshotsArgs, HoldSnapshotsArgs, NewSnapshots, ReleaseHoldsArgs, RenameSnapshotArgs,
    RollbackResourceArgs, SnapshotTree, Snapshots,
};

use crate::block::Owned;
use crate::call::{Fail, pointer, report, status};
use crate::give::{array, rlibzfs_names};
use crate::handle::{library, rlibzfs};
use crate::props::rlibzfs_new_prop;
use crate::take::{self, arg, each, listed, required, take};

/// How the snapshots of a call are picked.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_snapshot_select {
    /// Each by its full name, in `names`.
    RLIBZFS_SNAPSHOT_SELECT_NAMED = 0,
    /// Those with the one `name` of `resource` and of each filesystem and volume beneath it, as `zfs snapshot -r` and
    /// `zfs destroy -r` pick them.
    RLIBZFS_SNAPSHOT_SELECT_TREE = 1,
    /// Every snapshot that `resource` has.
    RLIBZFS_SNAPSHOT_SELECT_ALL = 2,
}

/// The snapshots that a call acts on. A field that belongs to another choice of `select` has to be zero.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_snapshot_selection {
    /// How they are picked.
    pub select: MaybeUninit<rlibzfs_snapshot_select>,
    /// For `RLIBZFS_SNAPSHOT_SELECT_NAMED`, their full names, all in one pool.
    pub names: *const *const c_char,
    /// How many there are.
    pub num_names: usize,
    /// For the other two, the filesystem or volume. It then has to be given.
    pub resource: *const c_char,
    /// For `RLIBZFS_SNAPSHOT_SELECT_TREE`, what follows the `@` in the name of each. It then has to be given.
    pub name: *const c_char,
    /// For `RLIBZFS_SNAPSHOT_SELECT_TREE`, filesystems and volumes to leave out with everything beneath them.
    pub exclude: *const *const c_char,
    /// How many there are.
    pub num_exclude: usize,
    /// For `RLIBZFS_SNAPSHOT_SELECT_ALL`, adds the snapshots of everything beneath `resource`.
    pub recursive: MaybeUninit<bool>,
}

#[derive(Debug)]
enum Selection<'a> {
    Named(Vec<&'a str>),
    Tree(&'a str, &'a str, Vec<&'a str>),
    All(&'a str, bool),
}

impl<'a> Selection<'a> {
    unsafe fn take(given: rlibzfs_snapshot_selection) -> Result<Self, Fail> {
        use rlibzfs_snapshot_select::*;
        let choices = [
            RLIBZFS_SNAPSHOT_SELECT_NAMED,
            RLIBZFS_SNAPSHOT_SELECT_TREE,
            RLIBZFS_SNAPSHOT_SELECT_ALL,
        ];
        let rlibzfs_snapshot_selection {
            select,
            names,
            num_names,
            resource,
            name,
            exclude,
            num_exclude,
            recursive,
        } = given;
        // SAFETY: the caller keeps the header's rules.
        let (select, names, resource, name, exclude, recursive) = unsafe {
            let resource: Option<&'a str> = arg!(resource);
            let name: Option<&'a str> = arg!(name);
            let recursive: bool = arg!(recursive);
            (
                listed(select, &choices.map(|choice| (choice, choice))).map_err(|fail| fail.at("select"))?,
                arg!(names, num_names),
                resource,
                name,
                arg!(exclude, num_exclude),
                recursive,
            )
        };
        let given = [
            ("names", !names.is_empty(), select == RLIBZFS_SNAPSHOT_SELECT_NAMED),
            ("resource", resource.is_some(), select != RLIBZFS_SNAPSHOT_SELECT_NAMED),
            ("name", name.is_some(), select == RLIBZFS_SNAPSHOT_SELECT_TREE),
            ("exclude", !exclude.is_empty(), select == RLIBZFS_SNAPSHOT_SELECT_TREE),
            ("recursive", recursive, select == RLIBZFS_SNAPSHOT_SELECT_ALL),
        ];
        if let Some((field, ..)) = given.iter().find(|(_, given, used)| *given && !used) {
            return Err(Fail::argument(format!("is given, but not for {select:?}")).at(field));
        }
        let resource = || required(resource).map_err(|fail| fail.at("resource"));
        Ok(match select {
            RLIBZFS_SNAPSHOT_SELECT_NAMED => Self::Named(names),
            RLIBZFS_SNAPSHOT_SELECT_TREE => {
                let name = required(name).map_err(|fail| fail.at("name"))?;
                Self::Tree(resource()?, name, exclude)
            }
            RLIBZFS_SNAPSHOT_SELECT_ALL => Self::All(resource()?, recursive),
        })
    }

    fn snapshots(&self) -> Snapshots<'_> {
        match self {
            Self::Named(names) => Snapshots::Named(names),
            Self::Tree(resource, name, exclude) => Snapshots::Tree(SnapshotTree {
                resource,
                name,
                exclude,
            }),
            Self::All(resource, recursive) => Snapshots::All {
                resource,
                recursive: *recursive,
            },
        }
    }

    fn new_snapshots(&self) -> Result<NewSnapshots<'_>, Fail> {
        match self.snapshots() {
            Snapshots::Named(names) => Ok(NewSnapshots::Named(names)),
            Snapshots::Tree(tree) => Ok(NewSnapshots::Tree(tree)),
            Snapshots::All { .. } => Err(Fail::argument("picks snapshots that exist").at("snapshots.select")),
        }
    }
}

/// Reads the selection of a call.
macro_rules! selection {
    ($snapshots:expr) => {
        Selection::take($snapshots).map_err(|fail| fail.at("snapshots"))?
    };
}

/// What `rlibzfs_create_snapshots()` takes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_create_snapshots_args {
    /// The new snapshots, named or in a tree.
    pub snapshots: rlibzfs_snapshot_selection,
    /// User properties to set on each, with their values in `text`.
    pub user_props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_user_props: usize,
}

/// Takes snapshots, all of them or none, in one transaction group. `created` gets their full names.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_create_snapshots(
    zfs: *const rlibzfs,
    args: *const rlibzfs_create_snapshots_args,
    created: *mut *mut rlibzfs_names,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        report(created, || {
            let rlibzfs_create_snapshots_args {
                snapshots,
                user_props,
                num_user_props,
            } = take::args(args);
            let selection = selection!(snapshots);
            let user_props = each(user_props, num_user_props, |prop| {
                let rlibzfs_new_prop { name, text, number: _ } = *prop;
                Ok((arg!(name), arg!(text)))
            });
            Ok(library(zfs)?.create_snapshots(&CreateSnapshotsArgs {
                snapshots: selection.new_snapshots()?,
                user_props: &user_props.map_err(|fail| fail.at("user_props"))?,
            })?)
        })
    }
}

/// What `rlibzfs_destroy_snapshots()` destroys.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_destroy_snapshots_args {
    /// The snapshots.
    pub snapshots: rlibzfs_snapshot_selection,
    /// Marks a snapshot that has holds or clones, so that it is destroyed once the last of them goes, rather than
    /// failing for it.
    pub defer: MaybeUninit<bool>,
    /// Releases their holds first. The holds stay released when the destroy then fails.
    pub release_holds: MaybeUninit<bool>,
    /// Destroys their clones first, wherever they are, with everything beneath them, which needs root.
    pub clones: MaybeUninit<bool>,
    /// Unmounts the snapshots and clones first, wherever they are mounted. Without it a mounted clone fails the whole
    /// call with `RLIBZFS_E_RESOURCE_MOUNTED`, and a snapshot fails with `EBUSY` while it is mounted anywhere but in
    /// `.zfs/snapshot`.
    pub unmount: MaybeUninit<bool>,
    /// Destroys each on its own, which needs root, so that those that cannot be destroyed do not keep the others.
    pub independently: MaybeUninit<bool>,
}

/// Destroys snapshots, all of them or none unless `independently` is set. One that does not exist is skipped.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_destroy_snapshots(
    zfs: *const rlibzfs,
    args: *const rlibzfs_destroy_snapshots_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let rlibzfs_destroy_snapshots_args {
            snapshots,
            defer,
            release_holds,
            clones,
            unmount,
            independently,
        } = take::args(args);
        let selection = selection!(snapshots);
        Ok(library(zfs)?.destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: selection.snapshots(),
            defer: arg!(defer),
            release_holds: arg!(release_holds),
            clones: arg!(clones),
            unmount: arg!(unmount),
            independently: arg!(independently),
        })?)
    })
}

/// What `rlibzfs_hold_snapshots()` and `rlibzfs_hold_snapshots_temporarily()` hold.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_hold_snapshots_args {
    /// The snapshots.
    pub snapshots: rlibzfs_snapshot_selection,
    /// The tag of each hold, which a snapshot can have once. It is shorter than 256 bytes, and that of a temporary hold
    /// shorter than 239. It has to be given.
    pub tag: *const c_char,
}

/// Holds snapshots, all of them or none, so that they cannot be destroyed until the holds are released. One that does
/// not exist is skipped, and `skipped` gets its name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_hold_snapshots(
    zfs: *const rlibzfs,
    args: *const rlibzfs_hold_snapshots_args,
    skipped: *mut *mut rlibzfs_names,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        report(skipped, || {
            let rlibzfs_hold_snapshots_args { snapshots, tag } = take::args(args);
            let selection = selection!(snapshots);
            Ok(library(zfs)?.hold_snapshots(&HoldSnapshotsArgs {
                snapshots: selection.snapshots(),
                tag: arg!(tag),
            })?)
        })
    }
}

/// Holds that `rlibzfs_free()` releases, as the end of the program does.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_temporary_holds {
    /// The names of the snapshots that are not held because they do not exist.
    pub skipped: *const *const c_char,
    /// How many there are.
    pub num_skipped: usize,
}

/// Holds snapshots until the program frees the result or ends, all of them or none. It logs nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_hold_snapshots_temporarily(
    zfs: *const rlibzfs,
    args: *const rlibzfs_hold_snapshots_args,
) -> *mut rlibzfs_temporary_holds {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe {
        let rlibzfs_hold_snapshots_args { snapshots, tag } = take::args(args);
        let selection = selection!(snapshots);
        let holds = library(zfs)?.hold_snapshots_temporarily(&HoldSnapshotsArgs {
            snapshots: selection.snapshots(),
            tag: arg!(tag),
        })?;
        let owned = Owned::new(|arena| {
            let (skipped, num_skipped) = array(holds.skipped(), arena);
            arena.keep(holds);
            rlibzfs_temporary_holds { skipped, num_skipped }
        });
        Ok(Some(owned.into_raw()))
    })
}

/// What `rlibzfs_release_holds()` releases.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_release_holds_args {
    /// The snapshots.
    pub snapshots: rlibzfs_snapshot_selection,
    /// The tag of the holds, or NULL for every hold that they have.
    pub tag: *const c_char,
}

/// Releases holds, all of them or none. It fails when a snapshot that is named does not have the tag, while in a tree
/// or among all snapshots one without it is skipped. A snapshot whose destroy was deferred goes with its last hold.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_release_holds(zfs: *const rlibzfs, args: *const rlibzfs_release_holds_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let rlibzfs_release_holds_args { snapshots, tag } = take::args(args);
        let selection = selection!(snapshots);
        Ok(library(zfs)?.release_holds(&ReleaseHoldsArgs {
            snapshots: selection.snapshots(),
            tag: arg!(tag),
        })?)
    })
}

/// What `rlibzfs_rename_snapshot()` renames.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_rename_snapshot_args {
    /// The snapshot. It has to be given.
    pub snapshot: *const c_char,
    /// Its new full name, of the same filesystem or volume. It has to be given.
    pub to: *const c_char,
    /// Renames the snapshot of the same name of everything beneath the filesystem or volume too.
    pub recursive: MaybeUninit<bool>,
    /// Leaves the snapshot mounted beneath `.zfs/snapshot`.
    pub no_unmount: MaybeUninit<bool>,
}

/// Renames a snapshot, as `zfs rename` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_rename_snapshot(
    zfs: *const rlibzfs,
    args: *const rlibzfs_rename_snapshot_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_rename_snapshot_args => RenameSnapshotArgs {
            snapshot, to, recursive, no_unmount,
        });
        Ok(library(zfs)?.rename_snapshot(&args)?)
    })
}

/// What `rlibzfs_rollback_resource()` rolls back.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_rollback_resource_args {
    /// The snapshot to roll its filesystem or volume back to. It has to be given.
    pub snapshot: *const c_char,
    /// Destroys the snapshots and bookmarks that are newer than it first. They stay destroyed when the rollback then
    /// fails.
    pub destroy_newer: MaybeUninit<bool>,
    /// Destroys the clones of the newer snapshots too, with everything beneath them, which needs root. It implies
    /// `destroy_newer`.
    pub destroy_clones: MaybeUninit<bool>,
    /// Unmounts the snapshots and clones that it destroys first, wherever they are mounted. Without it a mounted clone
    /// fails the call with `RLIBZFS_E_RESOURCE_MOUNTED`, and a newer snapshot fails it with `EBUSY` while it is mounted
    /// anywhere but in `.zfs/snapshot`.
    pub unmount: MaybeUninit<bool>,
}

/// Rolls a filesystem or volume back to a snapshot, as `zfs rollback` does. It fails with `EEXIST` when there are newer
/// snapshots or bookmarks, unless they are to be destroyed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_rollback_resource(
    zfs: *const rlibzfs,
    args: *const rlibzfs_rollback_resource_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_rollback_resource_args => RollbackResourceArgs {
            snapshot, destroy_newer, destroy_clones, unmount,
        });
        Ok(library(zfs)?.rollback_resource(&args)?)
    })
}

#[cfg(test)]
mod tests;
