// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::{HashMap, HashSet};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{
    ChannelProgramArgs, DEFAULT_INSTRUCTION_LIMIT, DEFAULT_MEMORY_LIMIT, DatasetListArgs, DestroyArgs, Errno, Ioc,
    ObjsetMask, ObjsetStatsArgs, SnapshotListArgs,
};

use super::mount::{own_mount_point, remove_mount_point, unmount_each};
use super::mounts::{ResourceMount, points_in_the_way};
use super::name::{ZFS_MAX_DATASET_NAME_LEN, check_name};
use super::{ResourceRefusal, ZfsType, kind_of, pool_of, resource_refused};
use crate::error::Error;
use crate::pool::altroot::Altroot;
use crate::props::{ZfsProp, ZfsTypes, prop_number, prop_value};
use crate::zfs::Zfs;

#[cfg(test)]
mod tests;

/// What [`Zfs::destroy_resource`] destroys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DestroyResourceArgs<'a> {
    /// The filesystem or volume, by its full name.
    pub resource: &'a str,
    /// Whether the filesystems and volumes beneath it, and the snapshots of each, go too, as `zfs destroy -r`
    /// destroys them.
    pub recursive: bool,
    /// Whether the clones of each snapshot that goes go too, wherever they are, with what is beneath them, their
    /// snapshots and the clones of those, as `zfs destroy -R` destroys them. It implies
    /// [`DestroyResourceArgs::recursive`].
    pub clones: bool,
    /// Whether every hold of each snapshot that goes is released first.
    pub release_holds: bool,
    /// Whether each mount of what goes is unmounted first, wherever it is in the caller's mount namespace, as
    /// `zfs destroy` unmounts them. Without it a mount refuses the call.
    pub unmount: bool,
    /// Whether a snapshot that goes but has holds or clones left is marked to be destroyed once the last of them
    /// goes, rather than fail, as truenas_pylibzfs's recursive destroy marks it. Its filesystem or volume is then
    /// left too. `zfs destroy -d` takes only snapshots.
    pub defer: bool,
}

/// A resource a destroy could not destroy, in [`Error::NotDestroyed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestroyFailure {
    /// Its full name.
    pub name: String,
    /// What it is, which tells a volume that is busy for a moment, while udev has a new one open, from a lasting
    /// failure.
    pub kind: ZfsType,
    /// Why, as the kernel said: `EBUSY` for a mounted filesystem, an open volume, a held snapshot or a filesystem
    /// with snapshots left, and `EEXIST` for one with children left or a snapshot with clones left.
    pub errno: Errno,
    /// The tags of the holds of a snapshot that failed with `EBUSY`.
    pub holds: Vec<String>,
    /// The clones of a snapshot that are left.
    pub clones: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Doomed {
    name: String,
    guid: u64,
    kind: ZfsType,
    held: bool,
    clones: Vec<String>,
    point: Option<String>,
}

impl Doomed {
    fn snapshot(name: String, guid: u64, props: Option<&NvList>) -> Self {
        Self {
            name,
            guid,
            kind: ZfsType::Snapshot,
            held: props
                .and_then(|props| prop_number(props, "userrefs"))
                .is_some_and(|refs| refs > 0),
            clones: clone_names(props),
            point: None,
        }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }
}

/// What [`Zfs::destroy_doomed`] destroys.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DoomedArgs<'a> {
    /// What the call names, for its errors.
    pub(crate) resource: &'a str,
    /// What programs destroy, in order, all in one pool.
    pub(crate) doomed: &'a [Doomed],
    /// The snapshots that the call names, which are among `doomed` only when it destroys them independently.
    pub(crate) snapshots: &'a [String],
    pub(crate) independently: bool,
    pub(crate) release_holds: bool,
    pub(crate) unmount: bool,
    pub(crate) defer: bool,
}

/// The most names one program destroys, well within the default instruction and memory limits.
const NAMES_PER_PROGRAM: usize = 10_000;

const PROGRAM: &str = include_str!("destroy/program.lua");

impl Zfs {
    /// Destroys a filesystem or volume, and with [`DestroyResourceArgs::recursive`] everything beneath it, as
    /// `zfs destroy [-r|-R]` destroys them.
    ///
    /// On its own, with nothing beneath it and no snapshots, it is destroyed (`ZFS_IOC_DESTROY`) with the hidden
    /// `%recv` child an interrupted receive leaves, which a delegated `destroy` and `mount` permission are enough for.
    /// Only when the kernel refuses it are its children and snapshots listed. When a filesystem has none but is busy,
    /// its mounts in the caller's mount namespace are looked for, which for one that is not mounted takes a system call
    /// for each mounted filesystem of its pool. Without [`DestroyResourceArgs::unmount`] any of them refuses the call,
    /// and otherwise each of them is unmounted and the destroy is sent again. The children and snapshots of a resource
    /// with an interrupted receive are listed before the destroy, because the kernel destroys `%recv` before it refuses
    /// a filesystem with other children. One that another caller destroys between the read and the destroy counts as
    /// destroyed, as `zfs_destroy` counts it, and nothing is logged.
    ///
    /// Recursively, what goes is put in the order `zfs_iter_dependents` (`lib/libzfs/libzfs_iter.c`) puts it: what is
    /// beneath a filesystem, then each of its snapshots after the clones of the snapshot, then the filesystem, with the
    /// `%recv` it has first. It reads each filesystem and volume with `ZFS_IOC_DATASET_LIST_NEXT`, its snapshots with
    /// `ZFS_IOC_SNAPSHOT_LIST_NEXT` and its `%recv` with `ZFS_IOC_OBJSET_STATS`. Then the mounts of all of it are
    /// looked for, and without [`DestroyResourceArgs::unmount`] any of them refuses the call. With
    /// [`DestroyResourceArgs::release_holds`] the holds of each held snapshot are released in one `ZFS_IOC_RELEASE`.
    /// Each mount found is unmounted, deepest first, a snapshot's too, which `zfs.sync.destroy` leaves busy. Then one
    /// channel program of this crate's (`ZFS_IOC_CHANNEL_PROGRAM`) destroys it all in one transaction group, or several
    /// for more than ten thousand resources, which needs the privilege of the pool's configuration, so root
    /// (`zfs_secpolicy_config`). The program destroys each resource only while it has the GUID it was read with, so one
    /// that another caller destroys and creates again under its name in the meantime is left, with those above it. It
    /// goes on past a resource it cannot destroy, as `zfs destroy -r` does, so that what can go goes, and those above
    /// it are left with it, unmounted. A program that does nothing runs first, outside syncing context, so that a
    /// caller without the privilege is refused before any hold is released or anything unmounted.
    ///
    /// The mount point directory of each filesystem that went is removed once it is empty, deepest first, with its
    /// `IMMUTABLE` attribute cleared first and any error ignored. A directory that stays gets the attribute back.
    /// Once all of it is gone, it logs `zfs destroy [-r|-R] <resource>` to the pool's history.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] for a name that is not a filesystem's or volume's, a pool's root, one with children
    /// or snapshots that is not destroyed recursively, a tree whose snapshots have clones outside it unless
    /// [`DestroyResourceArgs::clones`], and with [`ResourceRefusal::Mounted`] when anything that would go is mounted
    /// unless [`DestroyResourceArgs::unmount`], before anything is changed. [`Error::Unmount`] for a mount of the
    /// resource on its own that could not be unmounted, with nothing destroyed. [`Error::NotDestroyed`] with each
    /// resource that is left, when some could not be destroyed, and [`Error::Ioctl`] for the reads and the destroy.
    /// [`Error::HistoryNotLogged`] when all of it was done but the line could not be logged.
    pub fn destroy_resource(&self, args: &DestroyResourceArgs<'_>) -> Result<(), Error> {
        let name = args.resource;
        check_name(name, ZfsTypes::FILESYSTEM.union(ZfsTypes::VOLUME), false)?;
        if !name.contains('/') {
            return Err(resource_refused(name, ResourceRefusal::IsPool));
        }
        let top = self.device().objset_stats(&ObjsetStatsArgs {
            name,
            want: ObjsetMask::PROPS,
        })?;
        let (kind, _) = kind_of(Ioc::ObjsetStats, name, &top.stats)?;
        let altroot = self.altroot(pool_of(name), Altroot::Cached)?;
        let point = match kind {
            ZfsType::Filesystem => own_mount_point(name, &top.stats, top.props.as_ref(), altroot.as_deref())?,
            _ => None,
        };
        if !args.recursive && !args.clones {
            let receiving = top
                .props
                .is_some_and(|props| props.contains(ZfsProp::ReceiveResumeToken.name()));
            let destroyed = self.destroy_alone(name, kind, receiving, args.unmount)?;
            if let Some(point) = point {
                remove_mount_point(&point, true);
            }
            return if destroyed {
                self.log(|| format!("zfs destroy {name}"))
            } else {
                Ok(())
            };
        }
        let mut walk = DestroyWalk::new(self, name, args.clones, altroot.as_deref());
        walk.visit(name, top.stats.guid, kind, point)?;
        let DestroyWalk { doomed, outside, .. } = walk;
        if !outside.is_empty() {
            return Err(resource_refused(name, ResourceRefusal::HasClones(outside)));
        }
        self.destroy_doomed(&DoomedArgs {
            resource: name,
            doomed: &doomed,
            release_holds: args.release_holds,
            unmount: args.unmount,
            defer: args.defer,
            ..DoomedArgs::default()
        })?;
        self.log(|| {
            let flag = if args.clones { "-R" } else { "-r" };
            format!("zfs destroy {flag} {name}")
        })
    }

    /// Destroys a resource with nothing beneath it. Returns false when another caller did.
    fn destroy_alone(&self, name: &str, kind: ZfsType, receiving: bool, unmount: bool) -> Result<bool, Error> {
        let refuse_dependents = || match self.dependents(name, kind)? {
            dependents if dependents.is_empty() => Ok(()),
            dependents => Err(resource_refused(name, ResourceRefusal::HasDependents(dependents))),
        };
        let destroy = || self.device().destroy(&DestroyArgs { name, defer: false });
        if receiving {
            refuse_dependents()?;
        }
        let mut destroyed = destroy();
        if let Some(refusal @ (Errno::EBUSY | Errno::EEXIST)) = destroyed.as_ref().err().and_then(|e| e.errno()) {
            refuse_dependents()?;
            if refusal == Errno::EBUSY && kind == ZfsType::Filesystem {
                let mounts = self.mounts_to_unmount([name])?;
                if !unmount {
                    refuse_mounted(name, &mounts)?;
                }
                if let Some(e) = unmount_each(&mounts).into_iter().next() {
                    return Err(e);
                }
                destroyed = destroy();
            }
        }
        match destroyed {
            Ok(()) => Ok(true),
            Err(e) if e.errno() == Some(Errno::ENOENT) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    pub(crate) fn clone_trees(&self, snapshots: &[String]) -> Result<Vec<Doomed>, Error> {
        Ok(self.snapshot_trees(snapshots, true)?.0)
    }

    pub(crate) fn snapshot_trees(
        &self,
        snapshots: &[String],
        clones: bool,
    ) -> Result<(Vec<Doomed>, Vec<Doomed>), Error> {
        let Some(first) = snapshots.first() else {
            return Ok((Vec::new(), Vec::new()));
        };
        let (altroot, _) = self.mount_pool(first)?;
        let mut walk = DestroyWalk::new(self, "", true, altroot.as_deref());
        let mut own = Vec::new();
        for snapshot in snapshots {
            let found = match self.device().objset_stats(&ObjsetStatsArgs {
                name: snapshot,
                want: ObjsetMask::PROPS,
            }) {
                Ok(found) => found,
                Err(e) if e.errno() == Some(Errno::ENOENT) => continue,
                Err(e) => return Err(e.into()),
            };
            let doomed = Doomed::snapshot(snapshot.clone(), found.stats.guid, found.props.as_ref());
            if clones {
                walk.visit_clones(&doomed.clones)?;
            }
            own.push(doomed);
        }
        let trees: HashSet<&str> = walk.doomed.iter().map(|doomed| doomed.name.as_str()).collect();
        own.retain(|doomed| !trees.contains(doomed.name.as_str()));
        Ok((walk.doomed, own))
    }

    /// Unmounts what goes, or refuses the call when anything but a snapshot destroyed independently is mounted, and
    /// then destroys `doomed`.
    pub(crate) fn destroy_doomed(&self, args: &DoomedArgs<'_>) -> Result<(), Error> {
        let doomed = args.doomed;
        if let Some(first) = doomed.first() {
            self.may_run_programs(pool_of(&first.name))?;
        }
        let names = doomed.iter().map(Doomed::name);
        let mut mounts = self.mounts_to_unmount(names.chain(args.snapshots.iter().map(String::as_str)))?;
        if !args.unmount {
            if args.independently {
                mounts.retain(|mount| mount.in_snapdir() || !args.snapshots.contains(&mount.source));
            }
            refuse_mounted(args.resource, &mounts)?;
        }
        let held: Vec<String> = doomed
            .iter()
            .filter(|doomed| doomed.held)
            .map(|doomed| doomed.name.clone())
            .collect();
        if args.release_holds && !held.is_empty() {
            self.release_every_hold(&held)?;
        }
        unmount_each(&mounts);
        let failed = self.destroy_in_programs(doomed, args.defer, NAMES_PER_PROGRAM)?;
        let mut points: Vec<&str> = doomed
            .iter()
            .filter(|doomed| !failed.contains_key(&doomed.name))
            .filter_map(|doomed| doomed.point.as_deref())
            .collect();
        points.sort_unstable_by(|a, b| b.cmp(a));
        for point in points {
            remove_mount_point(point, true);
        }
        match failed.is_empty() {
            true => Ok(()),
            false => Err(self.not_destroyed(args.resource, doomed, &failed)),
        }
    }

    fn may_run_programs(&self, pool: &str) -> Result<(), Error> {
        self.device().channel_program(&ChannelProgramArgs {
            pool,
            program: "return 0",
            arg: &NvList::new(),
            sync: false,
            instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
            memory_limit: DEFAULT_MEMORY_LIMIT,
        })?;
        Ok(())
    }

    fn dependents(&self, name: &str, kind: ZfsType) -> Result<Vec<String>, Error> {
        let mut found = Vec::new();
        if kind == ZfsType::Filesystem {
            for child in self.device().dataset_list(&DatasetListArgs {
                parent: name,
                want: ObjsetMask::empty(),
            })? {
                found.push(child?.name);
            }
        }
        for snapshot in self.device().snapshot_list(&SnapshotListArgs {
            dataset: name,
            want: ObjsetMask::empty(),
            min_txg: None,
            max_txg: None,
        })? {
            found.push(snapshot?.name);
        }
        Ok(found)
    }

    fn destroy_in_programs(
        &self,
        doomed: &[Doomed],
        defer: bool,
        per_program: usize,
    ) -> Result<HashMap<String, Errno>, Error> {
        let ioc = Ioc::ChannelProgram;
        let mut failed = HashMap::new();
        for part in doomed.chunks(per_program) {
            let names: Vec<&str> = part.iter().map(|doomed| doomed.name.as_str()).collect();
            let mut arg = NvList::new();
            arg.push_string_array("names", &names).map_err(|_| Error::BadReply {
                ioc,
                what: "a name the program cannot take",
            })?;
            let guids = part.iter().map(|doomed| doomed.guid).collect();
            arg.push("guids", NvValue::Uint64Array(guids)).expect("a short name");
            arg.push("defer", NvValue::BooleanValue(defer)).expect("a short name");
            let output = self.device().channel_program(&ChannelProgramArgs {
                pool: pool_of(names[0]),
                program: PROGRAM,
                arg: &arg,
                sync: true,
                instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
                memory_limit: DEFAULT_MEMORY_LIMIT,
            })?;
            let bad = || Error::BadReply {
                ioc,
                what: "a destroy program's result that is not each name with its error",
            };
            let Some(NvValue::Nvlist(returned)) = output.get("return") else {
                return Err(bad());
            };
            for pair in returned {
                let (Some(name), NvValue::Int64(errno)) = (pair.name_str(), pair.value()) else {
                    return Err(bad());
                };
                let errno = i32::try_from(*errno).map_err(|_| bad())?;
                failed.insert(name.to_owned(), Errno(errno));
            }
        }
        Ok(failed)
    }

    fn not_destroyed(&self, resource: &str, doomed: &[Doomed], failed: &HashMap<String, Errno>) -> Error {
        let failures = doomed
            .iter()
            .filter_map(|doomed| {
                let errno = *failed.get(&doomed.name)?;
                let holds = match (doomed.kind, errno) {
                    (ZfsType::Snapshot, Errno::EBUSY) => self
                        .snapshot_holds(&doomed.name)
                        .map(|holds| holds.into_keys().collect())
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                let clones = doomed
                    .clones
                    .iter()
                    .filter(|clone| failed.contains_key(*clone))
                    .cloned()
                    .collect();
                Some(DestroyFailure {
                    name: doomed.name.clone(),
                    kind: doomed.kind,
                    errno,
                    holds,
                    clones,
                })
            })
            .collect();
        Error::NotDestroyed {
            resource: resource.to_owned(),
            failures,
        }
    }
}

struct DestroyWalk<'a> {
    zfs: &'a Zfs,
    top: &'a str,
    clones: bool,
    altroot: Option<&'a str>,
    seen: HashSet<String>,
    doomed: Vec<Doomed>,
    outside: Vec<String>,
}

impl<'a> DestroyWalk<'a> {
    fn new(zfs: &'a Zfs, top: &'a str, clones: bool, altroot: Option<&'a str>) -> Self {
        Self {
            zfs,
            top,
            clones,
            altroot,
            seen: HashSet::new(),
            doomed: Vec::new(),
            outside: Vec::new(),
        }
    }

    fn visit(&mut self, name: &str, guid: u64, kind: ZfsType, point: Option<String>) -> Result<(), Error> {
        if !self.seen.insert(name.to_owned()) {
            return Ok(());
        }
        let recv = format!("{name}/%recv");
        self.seen.insert(recv.clone());
        if recv.len() < ZFS_MAX_DATASET_NAME_LEN
            && let Some(found) = self.zfs.objset_if_any(&recv, ObjsetMask::empty())?
        {
            self.doomed.push(Doomed {
                name: recv,
                guid: found.stats.guid,
                kind,
                held: false,
                clones: Vec::new(),
                point: None,
            });
        }
        if kind == ZfsType::Filesystem {
            let children = self
                .zfs
                .device()
                .dataset_list(&DatasetListArgs {
                    parent: name,
                    want: ObjsetMask::PROPS,
                })?
                .collect::<Result<Vec<_>, _>>()?;
            for child in children {
                let (kind, _) = kind_of(Ioc::DatasetListNext, &child.name, &child.stats)?;
                let point = self.point(kind, &child.name, &child.stats, child.props.as_ref())?;
                self.visit(&child.name, child.stats.guid, kind, point)?;
            }
        }
        let snapshots = self
            .zfs
            .device()
            .snapshot_list(&SnapshotListArgs {
                dataset: name,
                want: ObjsetMask::PROPS,
                min_txg: None,
                max_txg: None,
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for snapshot in snapshots {
            let doomed = Doomed::snapshot(snapshot.name, snapshot.stats.guid, snapshot.props.as_ref());
            self.visit_clones(&doomed.clones)?;
            self.doomed.push(doomed);
        }
        self.doomed.push(Doomed {
            name: name.to_owned(),
            guid,
            kind,
            held: false,
            clones: Vec::new(),
            point,
        });
        Ok(())
    }

    fn visit_clones(&mut self, clones: &[String]) -> Result<(), Error> {
        for clone in clones {
            let beneath = clone.strip_prefix(self.top).is_some_and(|rest| rest.starts_with('/'));
            if !beneath && !self.clones {
                self.outside.push(clone.clone());
                continue;
            }
            if self.seen.contains(clone) {
                continue;
            }
            let found = match self.zfs.device().objset_stats(&ObjsetStatsArgs {
                name: clone,
                want: ObjsetMask::PROPS,
            }) {
                Ok(found) => found,
                Err(e) if e.errno() == Some(Errno::ENOENT) => continue,
                Err(e) => return Err(e.into()),
            };
            let (kind, _) = kind_of(Ioc::ObjsetStats, clone, &found.stats)?;
            let point = self.point(kind, clone, &found.stats, found.props.as_ref())?;
            self.visit(clone, found.stats.guid, kind, point)?;
        }
        Ok(())
    }

    fn point(
        &self,
        kind: ZfsType,
        name: &str,
        stats: &truenas_zfs_ioctl::ObjsetStats,
        props: Option<&NvList>,
    ) -> Result<Option<String>, Error> {
        match kind {
            ZfsType::Filesystem => own_mount_point(name, stats, props, self.altroot),
            _ => Ok(None),
        }
    }
}

fn refuse_mounted(resource: &str, mounts: &[ResourceMount]) -> Result<(), Error> {
    match points_in_the_way(mounts) {
        points if points.is_empty() => Ok(()),
        points => Err(resource_refused(resource, ResourceRefusal::Mounted(points))),
    }
}

pub(crate) fn clone_names(props: Option<&NvList>) -> Vec<String> {
    let Some(NvValue::Nvlist(names)) = props.and_then(|props| prop_value(props, "clones")) else {
        return Vec::new();
    };
    names
        .iter()
        .filter_map(|pair| pair.name_str().map(str::to_owned))
        .collect()
}
