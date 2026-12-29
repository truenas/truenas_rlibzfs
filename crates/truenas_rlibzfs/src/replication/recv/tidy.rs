// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

use truenas_nvpair::{NvList, NvValue};
use truenas_ros::mount::MntFlags;
use truenas_zfs_ioctl::{
    ChangeKeyArgs, DestroyArgs, DestroySnapshotsArgs, Errno, KeyChange, ObjsetMask, ObjsetStatsArgs, PoolGetPropsArgs,
    RenameArgs, SetPropsArgs,
};

use super::{Package, Receive};
use crate::error::Error;
use crate::pool::SPA_VERSION_USERREFS;
use crate::props::ZfsProp;
use crate::props::{prop_number, prop_string};
use crate::replication::header::{Gather, StreamFs, by_snapshot_guid, gather};
use crate::resource::encryption::encrypted_in;
use crate::resource::{ZfsType, pool_of};
use crate::zfs::Zfs;

/// The number of the last temporary `recv-<pid>-<n>` name, which `recv_rename` counts in a `static int`.
static RENAME_SEQ: AtomicU64 = AtomicU64::new(0);

impl Zfs {
    /// Which of two snapshots of `local` was created first, as `created_before` answers.
    fn created_before(&self, local: &[StreamFs], index: &HashMap<u64, (usize, &str)>, first: u64, second: u64) -> i8 {
        if second == 0 {
            return 0;
        }
        if first == 0 {
            return 1;
        }
        let txg = |guid: u64| {
            let (at, snapshot) = index.get(&guid)?;
            let name = format!("{}@{snapshot}", local[*at].name);
            self.snapshot_stats(&name).ok().flatten().map(|(_, txg)| txg)
        };
        match (txg(first), txg(second)) {
            (Some(first), Some(second)) => match first.cmp(&second) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Greater => 1,
                std::cmp::Ordering::Equal => 0,
            },
            _ => -1,
        }
    }

    fn defers_destroys(&self, pool: &str) -> bool {
        let Ok(props) = self.device().pool_get_props(&PoolGetPropsArgs { pool, opt_in: &[] }) else {
            return false;
        };
        prop_number(&props, "version").is_none_or(|version| version >= SPA_VERSION_USERREFS)
    }
}

impl Receive<'_, '_> {
    fn unmount_flags(&self) -> MntFlags {
        match self.args.force {
            true => MntFlags::UMOUNT_NOFOLLOW | MntFlags::MNT_FORCE,
            false => MntFlags::UMOUNT_NOFOLLOW,
        }
    }

    /// Renames, destroys and promotes what is beneath `tofs` to match the header of a compound stream of an incremental
    /// replication, as `recv_incremental_replication` does.
    pub(super) fn tidy(&self, tofs: &str, package: &Package, mut renamed: Option<&mut Vec<String>>) -> Vec<String> {
        let (Some(header), true) = (&package.header, package.recursive()) else {
            return Vec::new();
        };
        let Some(fromsnap) = header.from.as_deref() else {
            return Vec::new();
        };
        loop {
            let local = match gather(
                self.zfs,
                &Gather {
                    fs: tofs,
                    from: Some(fromsnap),
                    recursive: true,
                    raw: true,
                    replicate: true,
                    ..Gather::default()
                },
            ) {
                Ok(local) => local,
                Err(_) => return vec![tofs.to_owned()],
            };
            let local_index = by_snapshot_guid(&local);
            let mut deleted = HashSet::new();
            let mut needagain: Vec<String> = Vec::new();
            let mut progress = false;
            'fs: for fs in &local {
                let mut stream_fs = fs
                    .snaps
                    .iter()
                    .find_map(|(_, guid)| package.index.get(guid).map(|(at, _)| *at));
                let originguid = fs.origin.unwrap_or(0);
                let stream_originguid = stream_fs.and_then(|at| header.fss[at].origin).unwrap_or(0);
                let known = |guid: u64| guid == 0 || local_index.contains_key(&guid);
                if stream_fs.is_some()
                    && originguid != stream_originguid
                    && known(originguid)
                    && known(stream_originguid)
                {
                    match self
                        .zfs
                        .created_before(&local, &local_index, stream_originguid, originguid)
                    {
                        1 if self.zfs.device().promote(&fs.name).is_ok() => progress = true,
                        -1 => {
                            needagain.push(fs.name.clone());
                            return needagain;
                        }
                        _ => {}
                    }
                    needagain.push(fs.name.clone());
                    continue;
                }
                let mut fromguid = 0;
                for (snap, guid) in &fs.snaps {
                    let name = format!("{}@{snap}", fs.name);
                    let Some((at, stream_snap)) = package.index.get(guid) else {
                        if !self.args.force {
                            continue;
                        }
                        match self.recv_destroy(&name, fs.name.len() + 1) {
                            true => progress = true,
                            false => needagain.push(name),
                        }
                        deleted.insert(*guid);
                        continue;
                    };
                    stream_fs = Some(*at);
                    if let Some(props) = header.fss[*at].snapprops(stream_snap) {
                        let _ = self.zfs.device().set_props(&SetPropsArgs {
                            name: &name,
                            props,
                            received: true,
                        });
                    }
                    if snap != stream_snap {
                        let tryname = format!("{}@{stream_snap}", fs.name);
                        match self.recv_rename(&name, Some(&tryname), fs.name.len() + 1).0 {
                            true => progress = true,
                            false => needagain.push(name),
                        }
                    }
                    if stream_snap == fromsnap {
                        fromguid = *guid;
                    }
                }
                let Some(stream_at) = stream_fs else {
                    if !self.args.force {
                        continue;
                    }
                    match self.recv_destroy(&fs.name, tofs.len() + 1) {
                        true => progress = true,
                        false => needagain.push(fs.name.clone()),
                    }
                    deleted.insert(fs.parent_from);
                    continue;
                };
                if fromguid == 0 {
                    continue;
                }
                let stream_nvfs = &header.fss[stream_at];
                let (parent_from, stream_parent_from) = (fs.parent_from, stream_nvfs.parent_from);
                let moved = stream_parent_from != 0 && parent_from != 0 && stream_parent_from != parent_from;
                if moved && deleted.contains(&parent_from) {
                    progress = true;
                    needagain.push(fs.name.clone());
                    break 'fs;
                }
                let s1 = fs.name.rfind('/').map(|at| &fs.name[at..]);
                let s2 = stream_nvfs.name.rfind('/').map(|at| &stream_nvfs.name[at..]);
                let renamed_here = tofs != fs.name && s1.is_some() && s2.is_some() && s1 != s2;
                if moved || renamed_here {
                    let tryname = local_index
                        .get(&stream_parent_from)
                        .map(|(at, _)| format!("{}{}", local[*at].name, s2.unwrap_or_default()));
                    let (ok, newname) = self.recv_rename(&fs.name, tryname.as_deref(), tofs.len() + 1);
                    if let (Some(renamed), Some(newname)) = (renamed.as_deref_mut(), newname)
                        && !renamed.contains(&newname)
                    {
                        renamed.push(newname);
                    }
                    match ok {
                        true => progress = true,
                        false => needagain.push(fs.name.clone()),
                    }
                }
            }
            if needagain.is_empty() || !progress {
                return needagain;
            }
        }
    }

    /// Renames `name` to `tryname`, or failing that to a temporary `recv-<pid>-<n>` name, as `recv_rename` does.
    fn recv_rename(&self, name: &str, tryname: Option<&str>, baselen: usize) -> (bool, Option<String>) {
        let Ok(Some(kind)) = self.zfs.kind_if_any(name) else {
            return (false, None);
        };
        let list = match kind {
            ZfsType::Filesystem => match self.zfs.rename_changelist(name) {
                Ok(list) => list,
                Err(_) => return (false, None),
            },
            _ => None,
        };
        if let Some(list) = &list
            && self.zfs.unmount_changelist(list, self.unmount_flags()).is_err()
        {
            return (false, None);
        }
        let mut newname = None;
        let mut moved_to = None;
        let mut ok = false;
        if let Some(tryname) = tryname {
            newname = Some(tryname.to_owned());
            if self.rename_impl(name, tryname).is_ok() {
                ok = true;
                moved_to = Some(tryname.to_owned());
            }
        }
        let temporary = name.get(baselen..).is_some_and(|rest| rest.starts_with("recv-"));
        if !ok && !temporary {
            let seq = RENAME_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
            let base = &name[..name.floor_char_boundary(baselen.min(name.len()))];
            let temp = format!("{base}recv-{}-{seq}", std::process::id());
            if self.rename_impl(name, &temp).is_ok() {
                moved_to = Some(temp.clone());
            }
            newname = Some(temp);
        }
        if let Some(list) = &list {
            let _ = match &moved_to {
                Some(to) => self.zfs.remount_changelist(&list.renamed(name, to), true),
                None => self.zfs.remount_changelist(list, false),
            };
        }
        (ok, newname)
    }

    /// Renames, and when the kernel refuses because the rename would take a filesystem out of its encryption root,
    /// makes it an encryption root of its own and tries again, as `recv_rename_impl` does. A clone is not made one,
    /// since libzfs opens its origin snapshot as a filesystem to find the encryption root, which fails.
    fn rename_impl(&self, from: &str, to: &str) -> Result<(), Error> {
        let rename = || {
            self.zfs.device().rename(&RenameArgs {
                from,
                to,
                recursive: false,
                no_unmount: false,
            })
        };
        match rename() {
            Err(e) if e.errno() == Some(Errno::EACCES) => {
                let found = self.zfs.device().objset_stats(&ObjsetStatsArgs {
                    name: from,
                    want: ObjsetMask::empty(),
                })?;
                if found.stats.origin.is_some() {
                    return Err(e.into());
                }
                self.zfs.device().change_key(&ChangeKeyArgs {
                    name: from,
                    change: KeyChange::ForceNewKey,
                })?;
                rename().map_err(Error::from)
            }
            other => other.map_err(Error::from),
        }
    }

    /// Destroys `name`, and renames what it could not destroy to a temporary name, as `recv_destroy` does.
    fn recv_destroy(&self, name: &str, baselen: usize) -> bool {
        let Ok(Some(kind)) = self.zfs.kind_if_any(name) else {
            return false;
        };
        let snapshot = kind == ZfsType::Snapshot;
        let defer = snapshot && self.zfs.defers_destroys(pool_of(name));
        let list = match kind {
            ZfsType::Filesystem => match self.zfs.name_changelist(name) {
                Ok(list) => Some(list),
                Err(_) => return false,
            },
            _ => None,
        };
        if let Some(list) = &list
            && self.zfs.unmount_changelist(list, self.unmount_flags()).is_err()
        {
            return false;
        }
        let destroyed = match snapshot {
            true => self
                .zfs
                .device()
                .destroy_snapshots(&DestroySnapshotsArgs {
                    snapshots: &[name],
                    defer,
                })
                .map(drop),
            false => self.zfs.device().destroy(&DestroyArgs { name, defer: false }),
        };
        if let Some(list) = &list {
            let rest = match destroyed {
                Ok(()) => list.without(name),
                Err(_) => list.clone(),
            };
            let _ = self.zfs.remount_changelist(&rest, false);
        }
        let lingers = defer && destroyed.is_ok() && matches!(self.zfs.kind_if_any(name), Ok(Some(_)));
        if destroyed.is_err() || lingers {
            return self.recv_rename(name, None, baselen).0;
        }
        true
    }

    /// Makes each filesystem and volume beneath `top` that the header of a raw compound stream marks as an encryption
    /// root one, and has each other one that is an encryption root inherit its parent's key, as
    /// `recv_fix_encryption_hierarchy` does.
    pub(super) fn fix_encryption_hierarchy(&self, top: &str, package: &Package) -> Vec<String> {
        let Some(header) = &package.header else {
            return Vec::new();
        };
        let local = match gather(
            self.zfs,
            &Gather {
                fs: top,
                recursive: header.recursive,
                raw: true,
                replicate: header.recursive,
                ..Gather::default()
            },
        ) {
            Ok(local) => local,
            Err(_) => return vec![top.to_owned()],
        };
        for fs in &local {
            if self.fix_encryption_root(top, fs, package).is_err() {
                return vec![fs.name.clone()];
            }
        }
        Vec::new()
    }

    fn fix_encryption_root(&self, top: &str, fs: &StreamFs, package: &Package) -> Result<(), Error> {
        let name = fs.name.as_str();
        let read = |name| {
            self.zfs.device().objset_stats(&ObjsetStatsArgs {
                name,
                want: ObjsetMask::PROPS,
            })
        };
        let found = read(name)?;
        let props = found.props.unwrap_or_default();
        if !encrypted_in(&props) {
            return Ok(());
        }
        let is_clone = found.stats.origin.is_some();
        let is_root = prop_string(&props, ZfsProp::EncryptionRoot.name()) == Some(name);
        let Some(stream_fs) = fs
            .snaps
            .iter()
            .find_map(|(_, guid)| package.find(*guid).map(|(stream_fs, _)| stream_fs))
        else {
            return Ok(());
        };
        if stream_fs.encryption_root {
            if !is_clone && !is_root {
                self.zfs.device().change_key(&ChangeKeyArgs {
                    name,
                    change: KeyChange::ForceNewKey,
                })?;
            }
            let location = ZfsProp::Keylocation.name();
            let wanted = stream_fs.props.as_ref().and_then(|props| match props.get(location) {
                Some(NvValue::String(text)) => text.to_str().ok(),
                _ => None,
            });
            if let Some(wanted) = wanted {
                let props = read(name)?.props.unwrap_or_default();
                if prop_string(&props, location) != Some(wanted) {
                    let mut set = NvList::new();
                    set.push_string(location, wanted).expect("a keylocation from a list");
                    self.zfs.device().set_props(&SetPropsArgs {
                        name,
                        props: &set,
                        received: false,
                    })?;
                }
            }
        }
        if !stream_fs.encryption_root && is_root && name != top {
            self.zfs.device().change_key(&ChangeKeyArgs {
                name,
                change: KeyChange::ForceInherit,
            })?;
        }
        Ok(())
    }
}
