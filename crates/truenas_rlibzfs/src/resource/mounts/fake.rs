// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::cell::{RefCell, RefMut};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use truenas_ros::errno::Errno;
use truenas_ros::mount::{FsConfig, MountAttr, SbFlags, StatmountMask};

use super::{Mount, ShownOptions};

#[derive(Debug, Default)]
pub(crate) struct FakeMounts {
    mounts: Vec<FakeMount>,
    names: HashMap<u32, String>,
    vanishing: Option<u64>,
    failing: Option<(u64, Errno)>,
    sourceless: bool,
    lists: usize,
    stats: usize,
}

#[derive(Debug)]
struct FakeMount {
    id: u64,
    superblock: Option<u32>,
    attr: MountAttr,
    point: PathBuf,
}

impl FakeMounts {
    pub(crate) fn mount(&mut self, id: u64, superblock: Option<u32>, attr: MountAttr) {
        let at = self.mounts.partition_point(|mount| mount.id < id);
        let mount = FakeMount {
            id,
            superblock,
            attr,
            point: PathBuf::from(format!("/mnt/{id}")),
        };
        self.mounts.insert(at, mount);
    }

    pub(crate) fn mount_at(&mut self, name: &str, point: &str) {
        self.mount_named(name, false).expect("a shared superblock");
        self.mounts.last_mut().expect("the new mount").point = PathBuf::from(point);
    }

    pub(crate) fn points(&self) -> Vec<String> {
        self.mounts
            .iter()
            .map(|mount| mount.point.display().to_string())
            .collect()
    }

    pub(crate) fn unmount(&mut self, id: u64) {
        self.mounts.retain(|mount| mount.id != id);
    }

    pub(crate) fn unmount_after_next_list(&mut self, id: u64) {
        self.vanishing = Some(id);
    }

    pub(crate) fn fail_next_stat(&mut self, id: u64, errno: Errno) {
        self.failing = Some((id, errno));
    }

    pub(crate) fn without_sources(&mut self, sourceless: bool) {
        self.sourceless = sourceless;
    }

    pub(crate) fn name(&mut self, superblock: u32, name: &str) {
        self.names.insert(superblock, name.to_owned());
    }

    pub(crate) fn calls(&mut self) -> (usize, usize) {
        (std::mem::take(&mut self.lists), std::mem::take(&mut self.stats))
    }

    /// A superblock that has a name but no mount here is one that only another mount namespace mounts.
    fn mount_named(&mut self, name: &str, exclusive: bool) -> Result<(), Errno> {
        let known = self
            .names
            .iter()
            .find(|(_, shown)| *shown == name)
            .map(|(minor, _)| *minor);
        if exclusive && known.is_some() {
            return Err(Errno::EBUSY);
        }
        let superblock = known.unwrap_or_else(|| self.names.keys().max().map_or(1, |minor| minor + 1));
        let id = self.mounts.last().map_or(1, |mount| mount.id + 1);
        self.name(superblock, name);
        self.mount(id, Some(superblock), MountAttr::empty());
        Ok(())
    }

    fn is_of(&self, mount: &FakeMount, name: &str) -> bool {
        mount
            .superblock
            .is_some_and(|superblock| self.names[&superblock] == name)
    }

    fn stat(&mut self, id: u64, mask: StatmountMask) -> Result<Mount, Errno> {
        self.stats += 1;
        if let Some((_, errno)) = self.failing.take_if(|(failing, _)| *failing == id) {
            return Err(errno);
        }
        let mount = self.mounts.iter().find(|mount| mount.id == id).ok_or(Errno::ENOENT)?;
        let has = |part| mask.contains(part);
        let source = mount.superblock.map_or("tmpfs", |superblock| &self.names[&superblock]);
        Ok(Mount {
            source: (has(StatmountMask::SB_SOURCE) && !self.sourceless).then(|| source.to_owned()),
            superblock: has(StatmountMask::SB_BASIC).then(|| mount.superblock.map(|minor| (0, minor))),
            point: has(StatmountMask::MNT_POINT).then(|| mount.point.clone()),
            options: ShownOptions {
                attr: has(StatmountMask::MNT_BASIC).then_some(mount.attr),
                sb: has(StatmountMask::SB_BASIC).then_some(SbFlags::empty()),
                zfs: has(StatmountMask::OPT_ARRAY).then(Vec::new),
            },
        })
    }
}

thread_local! {
    static INSTALLED: RefCell<Option<Rc<RefCell<FakeMounts>>>> = const { RefCell::new(None) };
}

#[derive(Debug)]
pub(crate) struct Installed(Rc<RefCell<FakeMounts>>);

impl Installed {
    pub(crate) fn get(&self) -> RefMut<'_, FakeMounts> {
        self.0.borrow_mut()
    }
}

impl Drop for Installed {
    fn drop(&mut self) {
        INSTALLED.with(|installed| installed.borrow_mut().take());
    }
}

pub(crate) fn install() -> Installed {
    let mounts = Rc::new(RefCell::new(FakeMounts::default()));
    INSTALLED.with(|installed| *installed.borrow_mut() = Some(mounts.clone()));
    Installed(mounts)
}

fn installed() -> Option<Rc<RefCell<FakeMounts>>> {
    INSTALLED.with(|installed| installed.borrow().clone())
}

pub(crate) fn mount(name: &str, create: &FsConfig<'_>) -> Option<Result<(), Errno>> {
    let exclusive = matches!(create, FsConfig::CreateExcl);
    Some(installed()?.borrow_mut().mount_named(name, exclusive))
}

/// Returns false without a fake table to unmount from.
pub(crate) fn unmount(id: u64) -> bool {
    let Some(mounts) = installed() else {
        return false;
    };
    mounts.borrow_mut().unmount(id);
    true
}

pub(crate) fn is_mounted(name: &str) -> bool {
    installed().is_some_and(|mounts| {
        let mounts = mounts.borrow();
        mounts.mounts.iter().any(|mount| mounts.is_of(mount, name))
    })
}

/// Unmounts a snapshot from `.zfs/snapshot`, as `zfs_unmount_snap` does.
pub(crate) fn unmount_from_snapdir(name: &str) {
    let Some(mounts) = installed() else {
        return;
    };
    let mut mounts = mounts.borrow_mut();
    let in_snapdir = mounts
        .mounts
        .iter()
        .find(|mount| mounts.is_of(mount, name) && mount.point.to_string_lossy().contains("/.zfs/snapshot/"))
        .map(|mount| mount.id);
    if let Some(id) = in_snapdir {
        mounts.unmount(id);
    }
}

pub(super) fn list() -> Option<Result<Vec<u64>, Errno>> {
    let mounts = installed()?;
    let mut mounts = mounts.borrow_mut();
    mounts.lists += 1;
    let ids = mounts.mounts.iter().map(|mount| mount.id).collect();
    if let Some(id) = mounts.vanishing.take() {
        mounts.unmount(id);
    }
    Some(Ok(ids))
}

pub(super) fn stat(id: u64, mask: StatmountMask) -> Option<Result<Mount, Errno>> {
    Some(installed()?.borrow_mut().stat(id, mask))
}
