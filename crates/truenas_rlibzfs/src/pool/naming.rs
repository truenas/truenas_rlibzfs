// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::OsStr;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use truenas_ros::AT_FDCWD;
use truenas_ros::sync_fs::{AtFlags, OFlag, OpenHow, StatxMask, freadlink, openat2, statx};

use crate::pool::config::Vdev;
use crate::pool::find::SEARCH_DIRS;

/// The links `realpath` follows before it fails with `ELOOP` (`__eloop_threshold`, glibc).
const MAX_LINKS: usize = 40;

/// How [`Vdev::name`] names a vdev, as the `VDEV_NAME_FOLLOW_LINKS` and `VDEV_NAME_PATH` flags of `zpool_vdev_name`
/// choose (`lib/libzfs/libzfs_pool.c`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VdevNameArgs {
    /// Whether a leaf's path has its symbolic links resolved first, as `realpath` resolves them. A path that cannot be
    /// resolved is kept as it is.
    pub follow_links: bool,
    /// Whether a disk keeps its whole path, rather than its name under the first directory of the import search path
    /// that holds it, such as `sda1` for `/dev/sda1`.
    pub full_path: bool,
}

impl Vdev {
    /// The type as `zpool status` names it: `raidz` with its parity, such as `raidz2`, `draid` with its parity, data
    /// disks per group, children and distributed spares, such as `draid2:4d:6c:0s`, and any other type as it is.
    pub fn type_name(&self) -> String {
        let parity = self.nparity.unwrap_or(0);
        match self.vdev_type.as_str() {
            "raidz" => format!("raidz{parity}"),
            "draid" => format!(
                "draid{parity}:{}d:{}c:{}s",
                self.draid_ndata.unwrap_or(0),
                self.children.len(),
                self.draid_nspares.unwrap_or(0)
            ),
            other => other.to_owned(),
        }
    }

    /// The name `zpool status` gives the vdev, as `zpool_vdev_name` gives it with `VDEV_NAME_TYPE_ID`: the GUID of a
    /// device that was missing when the pool was imported, the path of a leaf, and otherwise the [type
    /// name](Vdev::type_name) and the position among its siblings, such as `mirror-0`. A disk's path is shortened
    /// unless [`VdevNameArgs::full_path`] is set. The partition of a whole disk is kept, as libzfs keeps it when
    /// TrueNAS builds it (`TRUENAS_SCALE_NEVER_WHOLEDISK`). The root vdev is `root-0`, where `zpool status` shows the
    /// pool's name. Bytes of a path that are not UTF-8 are replaced.
    ///
    /// With [`VdevNameArgs::follow_links`] it reads the links in the path, one component at a time.
    pub fn name(&self, args: &VdevNameArgs) -> String {
        if self.not_present {
            return self.guid.to_string();
        }
        let Some(path) = &self.path else {
            return format!("{}-{}", self.type_name(), self.id);
        };
        let resolved = if args.follow_links { real_path(path) } else { None };
        let path = resolved.as_deref().unwrap_or(path).as_os_str().as_bytes();
        let path = if self.vdev_type == "disk" && !args.full_path {
            strip_path(path)
        } else {
            path
        };
        String::from_utf8_lossy(path).into_owned()
    }
}

fn strip_path(path: &[u8]) -> &[u8] {
    SEARCH_DIRS
        .iter()
        .find_map(|dir| path.strip_prefix(dir.as_bytes())?.strip_prefix(b"/"))
        .unwrap_or(path)
}

fn queue(todo: &mut Vec<Vec<u8>>, path: &[u8]) {
    if path.ends_with(b"/") {
        todo.push(b".".to_vec());
    }
    todo.extend(
        path.split(|&b| b == b'/')
            .filter(|name| !name.is_empty())
            .rev()
            .map(<[u8]>::to_vec),
    );
}

pub(crate) fn real_path(path: &Path) -> Option<PathBuf> {
    let path = path.as_os_str().as_bytes();
    if !path.starts_with(b"/") {
        return None;
    }
    let root = openat2(
        AT_FDCWD,
        "/",
        OpenHow::new().flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC),
    )
    .ok()?;
    let mut todo = Vec::new();
    queue(&mut todo, path);
    let mut dirs: Vec<(OwnedFd, Vec<u8>)> = Vec::new();
    let mut links = 0;
    while let Some(name) = todo.pop() {
        match name.as_slice() {
            b"." => continue,
            b".." => {
                dirs.pop();
                continue;
            }
            _ => {}
        }
        let parent = dirs.last().map_or(root.as_fd(), |(dir, _)| dir.as_fd());
        let how = OpenHow::new().flags(OFlag::O_PATH | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC);
        let fd = openat2(parent, name.as_slice(), how).ok()?;
        let stat = statx(&fd, "", AtFlags::AT_EMPTY_PATH, StatxMask::TYPE).ok()?;
        if stat.is_symlink() {
            links += 1;
            if links > MAX_LINKS {
                return None;
            }
            let target = freadlink(&fd).ok()?;
            let target = target.as_os_str().as_bytes();
            if target.starts_with(b"/") {
                dirs.clear();
            }
            queue(&mut todo, target);
        } else if stat.is_dir() || todo.is_empty() {
            dirs.push((fd, name));
        } else {
            return None;
        }
    }
    let mut out = PathBuf::from("/");
    out.extend(dirs.iter().map(|(_, name)| OsStr::from_bytes(name)));
    Some(out)
}

#[cfg(test)]
mod tests;
