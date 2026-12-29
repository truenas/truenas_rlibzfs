// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_zfs_ioctl::{
    DatasetListArgs, Errno, Ioc, Objset, ObjsetList, ObjsetMask, ObjsetStatsArgs, ObjsetType, SnapshotListArgs,
};

use super::mounts::{MountLookup, mount_parts, parts_for};
use super::props::{Context, received_props, resource_props};
use super::{Resource, ResourceArgs, ResourceMask, Want, ZfsType, kind_of, pool_of, untyped_receive};
use crate::error::Error;
use crate::pool::altroot::Altroot;
use crate::props::{ZfsProp, ZfsPropSet};
use crate::zfs::Zfs;

#[derive(Debug)]
pub(crate) struct Shared<'a> {
    zfs: &'a Zfs,
    altroot: Option<Option<String>>,
    fresh: bool,
    mounts: MountLookup<'a>,
    stored: bool,
}

impl<'a> Shared<'a> {
    pub(crate) fn new(zfs: &'a Zfs, altroot: Altroot<'_>) -> Self {
        Self {
            zfs,
            altroot: match altroot {
                Altroot::Known(root) => Some(root.map(str::to_owned)),
                Altroot::Cached | Altroot::Fresh => None,
            },
            fresh: altroot == Altroot::Fresh,
            mounts: MountLookup::new(&zfs.mounts),
            stored: false,
        }
    }

    /// Reads nothing from the mount table, so that a property a mount overrides keeps the value it holds, as libzfs
    /// reads the properties it makes a mount's options from (`zfs_add_option`, `lib/libzfs/libzfs_mount.c`).
    pub(crate) fn stored(self) -> Self {
        Self { stored: true, ..self }
    }

    pub(crate) fn resource(&mut self, ioc: Ioc, objset: Objset, want: &Want) -> Result<Resource, Error> {
        let Objset {
            name,
            stats,
            props,
            zplprops,
            recvd_props: recvd,
            ..
        } = objset;
        let (kind, head) = kind_of(ioc, &name, &stats)?;
        let mut mask = ResourceMask::empty();
        if props.is_some() && want.mask.contains(ResourceMask::USER_PROPS) {
            mask |= ResourceMask::USER_PROPS;
        }
        if recvd.is_some() {
            mask |= ResourceMask::RECEIVED;
        }
        let filesystem = kind == ZfsType::Filesystem;
        let from_mount = !self.stored
            && kind != ZfsType::Volume
            && want
                .props
                .iter()
                .any(|prop| mount_parts(prop).is_some() && prop.desc().types.intersects(kind.as_types()));
        let mount = if from_mount {
            Some(self.mounts.options(&name, parts_for(want.props))?)
        } else {
            None
        };
        let mount_point = if want.mask.contains(ResourceMask::MOUNT_POINT) && kind != ZfsType::Volume {
            mask |= ResourceMask::MOUNT_POINT;
            self.mounts.point(&name)?
        } else {
            None
        };
        let received_mountpoint = recvd
            .as_ref()
            .is_some_and(|list| list.contains(ZfsProp::Mountpoint.name()));
        if (want.props.contains(ZfsProp::Mountpoint) || received_mountpoint) && filesystem && self.altroot.is_none() {
            let from = if self.fresh { Altroot::Fresh } else { Altroot::Cached };
            self.altroot = Some(self.zfs.altroot(pool_of(&name), from)?);
        }
        let clones = (kind == ZfsType::Snapshot
            && want.props.contains(ZfsProp::Clones)
            && stats.num_clones > 0
            && props
                .as_ref()
                .is_some_and(|list| !list.contains(ZfsProp::Clones.name())))
        .then(|| walk_clones(self.zfs, &name, stats.num_clones))
        .flatten();
        let cx = Context {
            name: &name,
            kind,
            head,
            stats: Some(&stats),
            props: props.as_ref(),
            zplprops: zplprops.as_ref(),
            mount: mount.as_ref().map(Option::as_ref),
            altroot: self.altroot.as_ref().and_then(|root| root.as_deref()),
            clones: clones.as_deref(),
            wanted: want.props,
            user: mask.contains(ResourceMask::USER_PROPS),
        };
        let props = resource_props(ioc, &cx)?;
        let altroot = self.altroot.as_ref().and_then(|root| root.as_deref());
        let received = recvd
            .map(|list| received_props(Ioc::ObjsetRecvdProps, &name, &list, altroot))
            .transpose()?;
        Ok(Resource {
            name,
            kind,
            stats,
            props,
            received,
            mount_point,
            mask,
        })
    }
}

/// The clones of `snapshot` as `zfs_get_clones_nvl` (`lib/libzfs/libzfs_dataset.c`) finds them when the kernel leaves
/// them out of the snapshot's properties. The kernel leaves them out when the snapshot's own list of clones does not
/// hold all `count` of them, as on a pool older than version 11 (`get_clones_stat_impl`, `module/zfs/dsl_dataset.c`).
fn walk_clones(zfs: &Zfs, snapshot: &str, count: u64) -> Option<Vec<String>> {
    let device = zfs.device();
    let pool = pool_of(snapshot);
    let want = ObjsetMask::empty();
    let mut found = Vec::new();
    let root = device.objset_stats(&ObjsetStatsArgs { name: pool, want }).ok()?;
    if root.stats.origin.as_deref() == Some(snapshot) {
        found.push(pool.to_owned());
    }
    let mut parents = vec![pool.to_owned()];
    while let Some(parent) = parents.pop() {
        if found.len() as u64 == count {
            break;
        }
        let Ok(children) = device.dataset_list(&DatasetListArgs { parent: &parent, want }) else {
            continue;
        };
        for child in children.map_while(Result::ok) {
            if child.stats.origin.as_deref() == Some(snapshot) {
                found.push(child.name.clone());
            }
            if child.stats.objset_type == ObjsetType::Filesystem {
                parents.push(child.name);
            }
        }
    }
    (found.len() as u64 == count).then_some(found)
}

/// The children or snapshots of a resource, from [`Zfs::child_resources`] and [`Zfs::snapshots`].
///
/// The kernel walks a ZAP with a cookie, in no order the caller can rely on unless
/// [`SnapshotsArgs::order`](crate::SnapshotsArgs::order) asks for one, so a resource created or destroyed during the
/// walk may or may not be listed. A filesystem or volume that a receive has not yet given a kind is left out, as libzfs
/// leaves it out, since a read of it fails with [`Error::BeingReceived`]. After an error the list ends.
#[derive(Debug)]
pub struct Resources<'a>(Feed<'a>);

#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
enum Feed<'a> {
    Listing {
        list: Option<ObjsetList<'a>>,
        want: Want,
        shared: Shared<'a>,
        parent: Option<String>,
    },
    Read(std::vec::IntoIter<Resource>),
    Failed(Option<Error>),
}

impl<'a> Resources<'a> {
    /// The resources `list` lists, which ends with an error of `ENOENT` when it lists nothing because `parent` does
    /// not exist, where the kernel ends a list of a parent that does not exist as it ends one with nothing more to
    /// list (`zfs_ioc_dataset_list_next`, `zfs_ioc_snapshot_list_next`).
    pub(crate) fn new(list: ObjsetList<'a>, want: Want, shared: Shared<'a>, parent: &str) -> Self {
        Self(Feed::Listing {
            list: Some(list),
            want,
            shared,
            parent: Some(parent.to_owned()),
        })
    }

    pub(crate) fn by_create_txg(self) -> Self {
        let mut read = Vec::new();
        for item in self {
            match item {
                Ok(resource) => read.push(resource),
                Err(e) => return Self(Feed::Failed(Some(e))),
            }
        }
        read.sort_by_key(|resource| resource.stats().creation_txg);
        read.dedup_by(|later, kept| {
            let same = later.stats().creation_txg == kept.stats().creation_txg;
            if same {
                std::mem::swap(later, kept);
            }
            same
        });
        Self(Feed::Read(read.into_iter()))
    }
}

impl Iterator for Resources<'_> {
    type Item = Result<Resource, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let (list, want, shared, parent) = match &mut self.0 {
            Feed::Listing {
                list,
                want,
                shared,
                parent,
            } => (list, want, shared, parent),
            Feed::Read(read) => return read.next().map(Ok),
            Feed::Failed(error) => return error.take().map(Err),
        };
        loop {
            let objsets = list.as_mut()?;
            let ioc = objsets.ioc();
            let Some(next) = objsets.next() else {
                *list = None;
                let parent = parent.take()?;
                return match shared.zfs.device().objset_stats(&ObjsetStatsArgs {
                    name: &parent,
                    want: ObjsetMask::empty(),
                }) {
                    Err(e) if e.errno() == Some(Errno::ENOENT) => Some(Err(e.into())),
                    _ => None,
                };
            };
            *parent = None;
            let item = match next {
                Ok(objset) if untyped_receive(&objset.stats) => continue,
                Ok(objset) => shared.resource(ioc, objset, want),
                Err(e) => Err(e.into()),
            };
            if item.is_err() {
                *list = None;
            }
            return Some(item);
        }
    }
}

/// A resource and everything beneath it, from [`Zfs::walk_resources`], each resource before its snapshots and its
/// children.
///
/// A child list that fails yields its error and ends, and the walk goes on with the rest. A filesystem or volume that
/// a receive has not yet given a kind is left out with everything beneath it, as libzfs leaves it out.
#[derive(Debug)]
pub struct Walk<'a> {
    want: Want,
    snapshots: bool,
    root: Option<Resource>,
    stack: Vec<Level<'a>>,
    shared: Shared<'a>,
}

#[derive(Debug)]
enum Level<'a> {
    List(ObjsetList<'a>),
    Failed(Option<truenas_zfs_ioctl::Error>),
}

impl Walk<'_> {
    fn enter(&mut self, resource: &Resource) {
        let dev = self.shared.zfs.device();
        let want = self.want.raw();
        if resource.kind == ZfsType::Filesystem {
            let children = dev.dataset_list(&DatasetListArgs {
                parent: &resource.name,
                want,
            });
            self.stack.push(Level::new(children));
        }
        if self.snapshots && resource.kind != ZfsType::Snapshot {
            let snapshots = dev.snapshot_list(&SnapshotListArgs {
                dataset: &resource.name,
                want,
                ..Default::default()
            });
            self.stack.push(Level::new(snapshots));
        }
    }
}

impl<'a> Level<'a> {
    fn new(list: Result<ObjsetList<'a>, truenas_zfs_ioctl::Error>) -> Self {
        match list {
            Ok(list) => Self::List(list),
            Err(e) => Self::Failed(Some(e)),
        }
    }
}

impl Iterator for Walk<'_> {
    type Item = Result<Resource, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(root) = self.root.take() {
            self.enter(&root);
            return Some(Ok(root));
        }
        loop {
            let (ioc, next) = match self.stack.last_mut()? {
                Level::List(list) => (list.ioc(), list.next()),
                Level::Failed(e) => (Ioc::DatasetListNext, e.take().map(Err)),
            };
            match next {
                None => {
                    self.stack.pop();
                }
                Some(Err(e)) => return Some(Err(e.into())),
                Some(Ok(objset)) if untyped_receive(&objset.stats) => {}
                Some(Ok(objset)) => {
                    let item = self.shared.resource(ioc, objset, &self.want);
                    if let Ok(resource) = &item {
                        self.enter(resource);
                    }
                    return Some(item);
                }
            }
        }
    }
}

/// What [`Zfs::child_resources`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChildResourcesArgs<'a> {
    /// The resource or pool whose children are listed.
    pub parent: &'a str,
    /// The properties wanted of each child, as for [`ResourceArgs::props`](crate::ResourceArgs::props).
    pub props: ZfsPropSet,
    /// The other parts wanted of each child.
    pub want: ResourceMask,
    /// Where the pool's alternate root comes from, which `mountpoint` needs.
    pub altroot: Altroot<'a>,
}

/// What [`Zfs::root_filesystems`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RootFilesystemsArgs {
    /// The properties wanted of each pool's root filesystem, as for
    /// [`ResourceArgs::props`](crate::ResourceArgs::props).
    pub props: ZfsPropSet,
    /// The other parts wanted of each.
    pub want: ResourceMask,
}

/// The root filesystem of each imported pool, from [`Zfs::root_filesystems`].
#[derive(Debug)]
pub struct RootFilesystems<'a> {
    zfs: &'a Zfs,
    names: std::vec::IntoIter<String>,
    props: ZfsPropSet,
    want: ResourceMask,
}

impl Iterator for RootFilesystems<'_> {
    type Item = Result<Resource, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        for name in self.names.by_ref() {
            match self.zfs.resource(&ResourceArgs {
                name: &name,
                props: self.props,
                want: self.want,
                altroot: Altroot::Cached,
            }) {
                Err(e) if e.errno() == Some(Errno::ENOENT) => {}
                other => return Some(other),
            }
        }
        None
    }
}

/// What [`Zfs::walk_resources`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WalkResourcesArgs<'a> {
    /// The resource or pool the walk starts at, which it returns first.
    pub root: &'a str,
    /// The properties wanted of each resource, as for [`ResourceArgs::props`](crate::ResourceArgs::props).
    pub props: ZfsPropSet,
    /// The other parts wanted of each resource.
    pub want: ResourceMask,
    /// Where the pool's alternate root comes from, which `mountpoint` needs.
    pub altroot: Altroot<'a>,
    /// Whether to return the snapshots of each filesystem and volume, before its children.
    pub snapshots: bool,
}

impl Zfs {
    /// Lists the filesystems and volumes directly beneath a resource (`ZFS_IOC_DATASET_LIST_NEXT`).
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::dataset_list`](truenas_zfs_ioctl::ZfsDevice::dataset_list) here. The kernel's errors
    /// arrive through the iterator, which ends with [`Error::Ioctl`] with `ENOENT` for a resource that does not
    /// exist, read with one more `ZFS_IOC_OBJSET_STATS` once it lists nothing.
    pub fn child_resources(&self, args: &ChildResourcesArgs<'_>) -> Result<Resources<'_>, Error> {
        let want = Want {
            props: args.props,
            mask: args.want,
        };
        let list = self.device().dataset_list(&DatasetListArgs {
            parent: args.parent,
            want: want.raw(),
        })?;
        Ok(Resources::new(list, want, Shared::new(self, args.altroot), args.parent))
    }

    /// The root filesystem of each imported pool, as truenas_pylibzfs's `iter_root_filesystems` lists them, in the
    /// order of [`Zfs::pool_names`], each read as [`Zfs::resource`] reads it. The names are listed first, so a pool
    /// exported or destroyed before its turn is left out. A pool whose root cannot be read, such as a suspended one,
    /// comes as an error and the iterator goes on, where libzfs leaves it out (`zfs_iter_root`).
    ///
    /// # Errors
    ///
    /// Those of [`Zfs::pool_names`] here, and those of [`Zfs::resource`] from the iterator.
    pub fn root_filesystems(&self, args: &RootFilesystemsArgs) -> Result<RootFilesystems<'_>, Error> {
        Ok(RootFilesystems {
            zfs: self,
            names: self.pool_names()?.into_iter(),
            props: args.props,
            want: args.want,
        })
    }

    /// Walks a resource and every filesystem and volume beneath it, depth first, and the snapshots of each when
    /// [`WalkResourcesArgs::snapshots`] is set, as `zfs list -r` does but in the kernel's order.
    ///
    /// # Errors
    ///
    /// Those of [`Zfs::resource`] for the root. The errors of the lists beneath it arrive through the iterator.
    pub fn walk_resources(&self, args: &WalkResourcesArgs<'_>) -> Result<Walk<'_>, Error> {
        let mut shared = Shared::new(self, args.altroot);
        let root = self.read_resource(
            &ResourceArgs {
                name: args.root,
                props: args.props,
                want: args.want,
                altroot: args.altroot,
            },
            &mut shared,
        )?;
        Ok(Walk {
            want: Want {
                props: args.props,
                mask: args.want,
            },
            snapshots: args.snapshots,
            root: Some(root),
            stack: Vec::new(),
            shared,
        })
    }
}
