// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::sync::{Arc, Mutex, MutexGuard};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::testing::{broken_pipe_blocked, file_of, name, pipe_size_of, put_nvlist, set_name, value};
use truenas_zfs_ioctl::{Errno, Ioc, REPLAY_RECORD_LEN};

use crate::error::Error;
use crate::replication::error::ReplicationError;
use crate::replication::stream::{
    Begin, FREE, Fletcher4, ReadBegin, SUBSTREAM, StreamFeatures, end_checksum, end_record, payload_len,
};
use crate::resource::destroy::clone_names;
use crate::resource::mounts::fake;
use crate::resource::{DMU_OST_ZFS, DMU_OST_ZVOL, ResourceRefusal};
use crate::zfs::Zfs;

pub(crate) fn prop_entry(value: impl Into<NvValue>, source: Option<&str>) -> NvValue {
    let mut entry = NvList::new();
    entry.push("value", value.into()).unwrap();
    if let Some(source) = source {
        entry.push_string("source", source).unwrap();
    }
    NvValue::Nvlist(entry)
}

#[derive(Debug, Default)]
pub(crate) struct Model {
    pub(crate) resources: BTreeMap<String, (u32, u64)>,
    pub(crate) holds: BTreeMap<String, BTreeMap<String, u64>>,
    pub(crate) bookmarks: BTreeMap<String, u64>,
    pub(crate) props: HashMap<String, NvList>,
    pub(crate) top_level: Vec<NvList>,
    pub(crate) pool: NvList,
    pub(crate) version: Option<u64>,
    pub(crate) unprivileged: bool,
    pub(crate) failing: Option<(Ioc, Errno)>,
    pub(crate) failing_for: Option<(Ioc, String, Errno)>,
    pub(crate) origins: HashMap<String, String>,
    pub(crate) sent: Vec<(Ioc, String, NvList)>,
    pub(crate) listed: Vec<(Ioc, String, bool)>,
    pub(crate) guids: HashMap<String, u64>,
    pub(crate) inconsistent: HashSet<String>,
    pub(crate) input: Option<Input>,
    pub(crate) unreceived: Vec<(String, i32)>,
    pub(crate) renamed: Vec<(String, String)>,
    pub(crate) set_received: Vec<(String, bool)>,
    pub(crate) error_flags: u64,
    /// Whether `ZFS_IOC_SEND_NEW` writes a stream of its snapshot to the descriptor it is given. It writes once the
    /// model is unlocked, so that a receive can go on while the send waits for room in a pipe.
    pub(crate) streams: Option<usize>,
    pub(crate) send_fails_after: Option<(Errno, usize)>,
    pub(crate) send_pipes: Vec<Option<usize>>,
    pub(crate) sends_block_broken_pipe: Vec<bool>,
    /// The descriptor whose closing ends the holds, with its inode.
    cleanup: Option<(i32, u64)>,
    /// Whether it was still open at each send.
    pub(crate) sends_held: Vec<bool>,
    pub(crate) cancel_after: Option<(usize, Arc<crate::replication::ReplicationCancel>)>,
    pub(crate) recreated_at_first_program: Vec<String>,
    txg: u64,
}

pub(crate) struct Input(pub(crate) Box<dyn Read + Send>);

impl fmt::Debug for Input {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Input")
    }
}

struct Counting<'a>(&'a mut dyn Read, u64);

impl Read for Counting<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1 += n as u64;
        Ok(n)
    }
}

impl Model {
    pub(crate) fn new(resources: &[(&str, u64)], volumes: &[&str]) -> Self {
        let mut model = Self::default();
        for &(name, txg) in resources {
            let head = name.split('@').next().unwrap();
            let kind = if volumes.contains(&head) {
                DMU_OST_ZVOL
            } else {
                DMU_OST_ZFS
            };
            model.resources.insert(name.to_owned(), (kind, txg));
            model.txg = model.txg.max(txg);
        }
        model
    }

    pub(crate) fn guid_of(&self, name: &str) -> u64 {
        self.guids.get(name).copied().unwrap_or_else(|| guid(name))
    }

    pub(crate) fn changes(&self) -> Vec<(Ioc, String, NvList)> {
        self.sent
            .iter()
            .filter(|(ioc, _, sent)| {
                let read =
                    *ioc == Ioc::ChannelProgram && matches!(sent.get("sync"), Some(NvValue::BooleanValue(false)));
                !read
                    && !matches!(
                        ioc,
                        Ioc::ObjsetStats
                            | Ioc::DatasetListNext
                            | Ioc::SnapshotListNext
                            | Ioc::GetHolds
                            | Ioc::GetBookmarks
                            | Ioc::PoolConfigs
                            | Ioc::PoolStats
                            | Ioc::PoolGetProps
                            | Ioc::LogHistory
                    )
            })
            .cloned()
            .collect()
    }

    pub(crate) fn snapshot_with(&mut self, snapshot: &str, clones: &[&str], tags: &[&str]) {
        let entry = |value: NvValue| prop_entry(value, None);
        let mut names = NvList::new();
        for clone in clones {
            names.push(clone, NvValue::Boolean).unwrap();
        }
        let props = self.props.entry(snapshot.to_owned()).or_default();
        props.push("clones", entry(NvValue::Nvlist(names))).unwrap();
        props
            .push("userrefs", entry(NvValue::Uint64(tags.len() as u64)))
            .unwrap();
        if !tags.is_empty() {
            let holds = tags.iter().map(|tag| ((*tag).to_owned(), 1_700_000_000)).collect();
            self.holds.insert(snapshot.to_owned(), holds);
        }
    }

    pub(crate) fn programs(&self) -> Vec<Vec<String>> {
        self.changes()
            .iter()
            .filter(|(ioc, ..)| *ioc == Ioc::ChannelProgram)
            .map(|(_, _, sent)| {
                let arg: &NvList = sent.lookup("arg").unwrap();
                let Some(NvValue::StringArray(names)) = arg.get("names") else {
                    panic!("names")
                };
                names.iter().map(|name| name.to_str().unwrap().to_owned()).collect()
            })
            .collect()
    }

    pub(crate) fn history(&self) -> Vec<String> {
        self.sent
            .iter()
            .filter(|(ioc, ..)| *ioc == Ioc::LogHistory)
            .map(|(_, _, list)| list.lookup::<&str>("message").unwrap().to_owned())
            .collect()
    }

    fn handle(
        &mut self,
        ioc: Ioc,
        cmd: &mut truenas_zfs_ioctl::testing::ZfsCmd,
        sent: &NvList,
        dst: &mut [u8],
    ) -> Result<(), Errno> {
        let target = name(cmd);
        if ioc == Ioc::ChannelProgram {
            for name in std::mem::take(&mut self.recreated_at_first_program) {
                let guid = self.guid_of(&name);
                self.guids.insert(name, !guid);
            }
        }
        if let Some((failing, errno)) = self.failing
            && failing == ioc
        {
            return Err(errno);
        }
        if let Some((failing, failed, errno)) = &self.failing_for
            && *failing == ioc
            && *failed == target
        {
            return Err(*errno);
        }
        match ioc {
            Ioc::ObjsetStats => {
                let &(kind, txg) = self.resources.get(&target).ok_or(Errno::ENOENT)?;
                self.stats(cmd, &target, kind, txg);
                if cmd.zc_simple == 0 {
                    put_nvlist(cmd, dst, self.props.get(&target).unwrap_or(&NvList::new()))?;
                }
                Ok(())
            }
            Ioc::DatasetListNext => {
                let children: Vec<(String, (u32, u64))> = self
                    .resources
                    .iter()
                    .filter(|(child, _)| {
                        let Some((parent, last)) = child.rsplit_once('/') else {
                            return false;
                        };
                        !child.contains('@') && parent == target && !last.contains(['%', '$'])
                    })
                    .map(|(child, entry)| (child.clone(), *entry))
                    .collect();
                self.next(cmd, dst, children)
            }
            Ioc::SnapshotListNext => {
                let min = sent.lookup::<u64>("snap_iter_min_txg").unwrap_or(0);
                let max = sent.lookup::<u64>("snap_iter_max_txg").unwrap_or(u64::MAX);
                let prefix = format!("{target}@");
                let snapshots: Vec<(String, (u32, u64))> = self
                    .resources
                    .iter()
                    .filter(|(snapshot, (_, txg))| snapshot.starts_with(&prefix) && (min..=max).contains(txg))
                    .map(|(snapshot, entry)| (snapshot.clone(), *entry))
                    .collect();
                self.next(cmd, dst, snapshots)
            }
            Ioc::Snapshot => {
                let snaps: &NvList = sent.lookup("snaps").unwrap();
                let mut errors = NvList::new();
                for pair in snaps {
                    let snapshot = pair.name_str().unwrap();
                    let head = snapshot.split('@').next().unwrap();
                    if self.resources.contains_key(snapshot) {
                        errors.push(snapshot, Errno::EEXIST.0).unwrap();
                    } else if !self.resources.contains_key(head) {
                        errors.push(snapshot, Errno::ENOENT.0).unwrap();
                    }
                }
                self.fail_with(cmd, dst, &errors)?;
                self.txg += 1;
                for pair in snaps {
                    let snapshot = pair.name_str().unwrap();
                    let kind = self.resources[snapshot.split('@').next().unwrap()].0;
                    self.resources.insert(snapshot.to_owned(), (kind, self.txg));
                }
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::DestroySnaps => {
                let snaps: &NvList = sent.lookup("snaps").unwrap();
                let defer = sent.contains("defer");
                let mut errors = NvList::new();
                for pair in snaps {
                    let snapshot = pair.name_str().unwrap();
                    fake::unmount_from_snapdir(snapshot);
                    if let Some(errno) = self.refusal(snapshot, defer) {
                        errors.push(snapshot, errno.0).unwrap();
                    }
                }
                self.fail_with(cmd, dst, &errors)?;
                for pair in snaps {
                    let snapshot = pair.name_str().unwrap();
                    if self.refusal(snapshot, false).is_none() {
                        self.resources.remove(snapshot);
                    }
                }
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::Hold => {
                self.cleanup = sent
                    .lookup::<i32>("cleanup_fd")
                    .ok()
                    .map(|fd| (fd, inode_of(fd).unwrap()));
                let holds: &NvList = sent.lookup("holds").unwrap();
                let mut errors = NvList::new();
                for pair in holds {
                    let snapshot = pair.name_str().unwrap();
                    let NvValue::String(tag) = pair.value() else {
                        panic!("a tag")
                    };
                    match self.resources.contains_key(snapshot) {
                        true => {
                            self.holds
                                .entry(snapshot.to_owned())
                                .or_default()
                                .insert(tag.to_str().unwrap().to_owned(), 1_700_000_000);
                        }
                        false => errors.push(snapshot, Errno::ENOENT.0).unwrap(),
                    }
                }
                put_nvlist(cmd, dst, &errors)
            }
            Ioc::Release => {
                let mut errors = NvList::new();
                for pair in sent {
                    let snapshot = pair.name_str().unwrap();
                    let NvValue::Nvlist(tags) = pair.value() else {
                        panic!("tags")
                    };
                    if !self.resources.contains_key(snapshot) {
                        errors.push(snapshot, Errno::ENOENT.0).unwrap();
                        continue;
                    }
                    for tag in tags {
                        let tag = tag.name_str().unwrap();
                        let held = self.holds.get_mut(snapshot).and_then(|holds| holds.remove(tag));
                        if held.is_none() {
                            errors.push(&format!("{snapshot}#{tag}"), Errno::ENOENT.0).unwrap();
                        }
                    }
                }
                put_nvlist(cmd, dst, &errors)
            }
            Ioc::GetHolds => {
                if !self.resources.contains_key(&target) {
                    return Err(Errno::ENOENT);
                }
                let mut list = NvList::new();
                for (tag, &time) in self.holds.get(&target).into_iter().flatten() {
                    list.push(tag, time).unwrap();
                }
                put_nvlist(cmd, dst, &list)
            }
            Ioc::GetBookmarks => {
                let prefix = format!("{target}#");
                let mut list = NvList::new();
                for (bookmark, &txg) in &self.bookmarks {
                    let Some(short) = bookmark.strip_prefix(&prefix) else {
                        continue;
                    };
                    let mut props = NvList::new();
                    for (prop, value) in [
                        ("guid", self.guid_of(bookmark)),
                        ("createtxg", txg),
                        ("creation", 1_700_000_000),
                    ] {
                        props.push(prop, prop_entry(value, None)).unwrap();
                    }
                    list.push(short, NvValue::Nvlist(props)).unwrap();
                }
                put_nvlist(cmd, dst, &list)
            }
            Ioc::DestroyBookmarks => {
                for pair in sent {
                    self.bookmarks.remove(pair.name_str().unwrap());
                }
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::Rollback => {
                let snapshot: &str = sent.lookup("target").unwrap();
                if let Some(size) = self.props.get(snapshot).and_then(|props| props.get("volsize")).cloned() {
                    let head = self.props.entry(target.clone()).or_default();
                    head.remove("volsize");
                    head.push("volsize", size).unwrap();
                }
                put_nvlist(cmd, dst, &{
                    let mut out = NvList::new();
                    out.push_string("target", snapshot).unwrap();
                    out
                })
            }
            Ioc::Clone => {
                let origin: &str = sent.lookup("origin").unwrap();
                let kind = self.resources.get(origin).ok_or(Errno::ENOENT)?.0;
                self.txg += 1;
                self.resources.insert(target, (kind, self.txg));
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::Create => {
                self.txg += 1;
                self.resources.insert(target, (DMU_OST_ZFS, self.txg));
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::Destroy => {
                if !self.resources.contains_key(&target) {
                    return Err(Errno::ENOENT);
                }
                let mut errno = self.destroy(&target, false);
                if errno == Errno::EEXIST.0 && self.resources.remove(&format!("{target}/%recv")).is_some() {
                    errno = self.destroy(&target, false);
                }
                match errno {
                    0 => Ok(()),
                    errno => Err(Errno(errno)),
                }
            }
            Ioc::ChannelProgram if self.unprivileged => Err(Errno::EPERM),
            Ioc::ChannelProgram if matches!(sent.get("sync"), Some(NvValue::BooleanValue(false))) => {
                let mut out = NvList::new();
                out.push("return", NvValue::Int64(0)).unwrap();
                put_nvlist(cmd, dst, &out)
            }
            Ioc::ChannelProgram => {
                let arg: &NvList = sent.lookup("arg").unwrap();
                let Some(NvValue::StringArray(names)) = arg.get("names") else {
                    panic!("names")
                };
                let Some(NvValue::Uint64Array(guids)) = arg.get("guids") else {
                    panic!("guids")
                };
                assert_eq!(names.iter().count(), guids.len());
                let defer = matches!(arg.get("defer"), Some(NvValue::BooleanValue(true)));
                let mut failed = NvList::new();
                for (name, &guid) in names.iter().zip(guids) {
                    let name = name.to_str().unwrap();
                    if self.resources.contains_key(name) && self.guid_of(name) == guid {
                        match self.destroy(name, defer) {
                            0 => {}
                            errno => failed.push(name, NvValue::Int64(i64::from(errno))).unwrap(),
                        }
                    }
                }
                let mut out = NvList::new();
                out.push("return", NvValue::Nvlist(failed)).unwrap();
                put_nvlist(cmd, dst, &out)
            }
            Ioc::PoolConfigs if cmd.zc_cookie == 1 => Err(Errno::EEXIST),
            Ioc::PoolConfigs => {
                cmd.zc_cookie = 1;
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::PoolGetProps => put_nvlist(cmd, dst, &self.pool),
            Ioc::PoolStats => {
                let mut config = config(self.top_level.clone());
                if let Some(version) = self.version {
                    config.remove("version");
                    config.push("version", version).unwrap();
                }
                put_nvlist(cmd, dst, &config)
            }
            Ioc::Rename if !target.contains('@') => {
                let to = value(cmd);
                if !self.resources.contains_key(&target) {
                    return Err(Errno::ENOENT);
                }
                if self.resources.contains_key(&to) {
                    return Err(Errno::EEXIST);
                }
                let moved = |name: &str| {
                    let rest = name.strip_prefix(target.as_str())?;
                    (rest.is_empty() || rest.starts_with(['/', '@', '#'])).then(|| format!("{to}{rest}"))
                };
                let rename = |name: String| moved(&name).unwrap_or(name);
                let pinned: Vec<(String, u64)> = self
                    .resources
                    .keys()
                    .filter_map(|name| moved(name).map(|to| (to, self.guid_of(name))))
                    .collect();
                self.resources = std::mem::take(&mut self.resources)
                    .into_iter()
                    .map(|(name, entry)| (rename(name), entry))
                    .collect();
                self.holds = std::mem::take(&mut self.holds)
                    .into_iter()
                    .map(|(name, tags)| (rename(name), tags))
                    .collect();
                self.bookmarks = std::mem::take(&mut self.bookmarks)
                    .into_iter()
                    .map(|(name, txg)| (rename(name), txg))
                    .collect();
                self.props = std::mem::take(&mut self.props)
                    .into_iter()
                    .map(|(name, props)| (rename(name), renamed_sources(&props, &moved)))
                    .collect();
                self.guids = std::mem::take(&mut self.guids)
                    .into_iter()
                    .map(|(name, guid)| (rename(name), guid))
                    .collect();
                self.guids.extend(pinned);
                self.inconsistent = std::mem::take(&mut self.inconsistent).into_iter().map(rename).collect();
                self.origins = std::mem::take(&mut self.origins)
                    .into_iter()
                    .map(|(name, origin)| (rename(name), rename(origin)))
                    .collect();
                self.renamed.push((target.clone(), to.clone()));
                Ok(())
            }
            Ioc::Rename => {
                let to = value(cmd);
                let entry = *self.resources.get(&target).ok_or(Errno::ENOENT)?;
                if self.resources.contains_key(&to) {
                    return Err(Errno::EEXIST);
                }
                self.resources.remove(&target);
                self.resources.insert(to.clone(), entry);
                if let Some(holds) = self.holds.remove(&target) {
                    self.holds.insert(to.clone(), holds);
                }
                if let Some(props) = self.props.remove(&target) {
                    self.props.insert(to.clone(), props);
                }
                let guid = self.guid_of(&target);
                self.guids.remove(&target);
                self.guids.insert(to.clone(), guid);
                self.renamed.push((target, to));
                Ok(())
            }
            Ioc::Promote => {
                self.promote(&target);
                Ok(())
            }
            Ioc::SetProp | Ioc::ChangeKey => Ok(()),
            Ioc::RecvNew => self.receive(sent, cmd, dst),
            Ioc::SendNew => put_nvlist(cmd, dst, &NvList::new()),
            Ioc::SendSpace => {
                let mut space = NvList::new();
                space.push("space", 1000u64).unwrap();
                put_nvlist(cmd, dst, &space)
            }
            Ioc::LogHistory => put_nvlist(cmd, dst, &NvList::new()),
            _ => panic!("unexpected {ioc}"),
        }
    }

    /// A receive as `dmu_recv_begin` checks it.
    fn receive(
        &mut self,
        sent: &NvList,
        cmd: &mut truenas_zfs_ioctl::testing::ZfsCmd,
        dst: &mut [u8],
    ) -> Result<(), Errno> {
        let snapshot: &str = sent.lookup("snapname").unwrap();
        let Some(NvValue::ByteArray(record)) = sent.get("begin_record") else {
            panic!("a begin record")
        };
        let read = crate::replication::stream::read_begin(&mut record.as_slice())
            .unwrap()
            .unwrap();
        let begin = &read.begin;
        let (fs, _) = snapshot.split_once('@').unwrap();
        let origin = sent.lookup::<&str>("origin").ok();
        if self.resources.contains_key(snapshot) {
            return Err(Errno::EEXIST);
        }
        if begin.from_guid == 0 || origin.is_some() {
            if self.resources.contains_key(fs) && !sent.contains("force") {
                return Err(Errno::EEXIST);
            }
            if origin.is_some_and(|origin| !self.resources.contains_key(origin)) {
                return Err(Errno::ENOENT);
            }
            let parent = fs.rsplit_once('/').map_or(fs, |(parent, _)| parent);
            if !self.resources.contains_key(fs) && !self.resources.contains_key(parent) {
                return Err(Errno::ENOENT);
            }
        } else {
            if !self.resources.contains_key(fs) {
                return Err(Errno::ENOENT);
            }
            let prefix = format!("{fs}@");
            let from = self
                .resources
                .keys()
                .any(|name| name.starts_with(&prefix) && self.guid_of(name) == begin.from_guid);
            if !from {
                return Err(Errno::ENODEV);
            }
        }
        let mut named;
        let input: &mut dyn Read = match self.input.as_mut() {
            Some(input) => input.0.as_mut(),
            None => {
                let Some(NvValue::Int32(fd)) = sent.get("input_fd") else {
                    return Err(Errno::EBADF);
                };
                named = file_of(*fd).map_err(|_| Errno::EBADF)?;
                &mut named
            }
        };
        let mut counted = Counting(input, 0);
        read_to_end_record(&mut counted, &read)?;
        let read_bytes = counted.1;
        let kind = if begin.objset_type == DMU_OST_ZVOL {
            DMU_OST_ZVOL
        } else {
            DMU_OST_ZFS
        };
        self.txg += 1;
        if !self.resources.contains_key(fs) {
            self.resources.insert(fs.to_owned(), (kind, self.txg));
            if let Some(origin) = origin {
                self.origins.insert(fs.to_owned(), origin.to_owned());
            }
        }
        self.resources.insert(snapshot.to_owned(), (kind, self.txg));
        self.guids.insert(snapshot.to_owned(), begin.to_guid);
        let mut errors = NvList::new();
        for (name, errno) in &self.unreceived {
            errors.push(name, *errno).unwrap();
        }
        let mut out = NvList::new();
        out.push("read_bytes", read_bytes).unwrap();
        out.push("error_flags", self.error_flags).unwrap();
        out.push("errors", NvValue::Nvlist(errors)).unwrap();
        put_nvlist(cmd, dst, &out)
    }

    fn stream_of(&self, snapshot: &str, sent: &NvList) -> Option<(i32, Vec<u8>)> {
        let frees = self.streams?;
        let Some(NvValue::Int32(fd)) = sent.get("fd") else {
            return None;
        };
        let from_guid = match sent.get("fromsnap") {
            Some(NvValue::String(from)) => self.guid_of(from.to_str().unwrap()),
            _ => 0,
        };
        let objset_type = self.resources.get(snapshot).map_or(DMU_OST_ZFS, |&(kind, _)| kind);
        let begin = substream_begin(snapshot, objset_type, self.guid_of(snapshot), from_guid);
        let record = begin.encode().unwrap();
        let mut stream = record.to_vec();
        let mut free = [0; REPLAY_RECORD_LEN];
        free[..4].copy_from_slice(&FREE.to_ne_bytes());
        for _ in 0..frees {
            stream.extend_from_slice(&free);
        }
        stream.extend_from_slice(&end_record(Some(Fletcher4::of(&stream))));
        Some((*fd, stream))
    }

    /// Moves the snapshots of a clone's origin up to the origin to the clone, which its origin becomes a clone of,
    /// as `dsl_dataset_promote` does.
    fn promote(&mut self, clone: &str) {
        let Some(origin) = self.origins.remove(clone) else {
            return;
        };
        let (parent, short) = origin.split_once('@').unwrap();
        let upto = self.resources[&origin].1;
        let prefix = format!("{parent}@");
        let moving: Vec<(String, (u32, u64))> = self
            .resources
            .iter()
            .filter(|(name, (_, txg))| name.starts_with(&prefix) && *txg <= upto)
            .map(|(name, entry)| (name.clone(), *entry))
            .collect();
        for (name, entry) in moving {
            let to = format!("{clone}@{}", &name[prefix.len()..]);
            let guid = self.guid_of(&name);
            self.resources.remove(&name);
            self.guids.remove(&name);
            self.resources.insert(to.clone(), entry);
            self.guids.insert(to, guid);
        }
        self.origins.insert(parent.to_owned(), format!("{clone}@{short}"));
    }

    fn next(
        &self,
        cmd: &mut truenas_zfs_ioctl::testing::ZfsCmd,
        dst: &mut [u8],
        entries: Vec<(String, (u32, u64))>,
    ) -> Result<(), Errno> {
        let Some((entry, (kind, txg))) = entries.into_iter().nth(cmd.zc_cookie as usize) else {
            return Err(Errno::ESRCH);
        };
        set_name(cmd, &entry);
        cmd.zc_cookie += 1;
        self.stats(cmd, &entry, kind, txg);
        if cmd.zc_simple == 0 {
            put_nvlist(cmd, dst, self.props.get(&entry).unwrap_or(&NvList::new()))?;
        }
        Ok(())
    }

    fn destroy(&mut self, name: &str, defer: bool) -> i32 {
        if let Some(errno) = self.refusal(name, defer) {
            return errno.0;
        }
        if self.refusal(name, false).is_none() {
            self.resources.remove(name);
        }
        0
    }

    /// Why the kernel's destroy checks refuse `name` (`dsl_destroy_head_check_impl` and
    /// `dsl_destroy_snapshot_check_impl`).
    fn refusal(&self, name: &str, defer: bool) -> Option<Errno> {
        let has = |separator| {
            let prefix = format!("{name}{separator}");
            self.resources.keys().any(|other| other.starts_with(&prefix))
        };
        if fake::is_mounted(name) {
            Some(Errno::EBUSY)
        } else if name.contains('@') {
            if defer {
                None
            } else if self.holds.get(name).is_some_and(|holds| !holds.is_empty()) {
                Some(Errno::EBUSY)
            } else if clone_names(self.props.get(name))
                .iter()
                .any(|clone| self.resources.contains_key(clone))
            {
                Some(Errno::EEXIST)
            } else {
                None
            }
        } else if has('@') {
            Some(Errno::EBUSY)
        } else if has('/') {
            Some(Errno::EEXIST)
        } else {
            None
        }
    }

    fn stats(&self, cmd: &mut truenas_zfs_ioctl::testing::ZfsCmd, name: &str, kind: u32, txg: u64) {
        let stats = &mut cmd.zc_objset_stats;
        stats.dds_type = kind;
        stats.dds_is_snapshot = u8::from(name.contains('@'));
        stats.dds_creation_txg = txg;
        stats.dds_guid = self.guid_of(name);
        stats.dds_inconsistent = u8::from(self.inconsistent.contains(name));
        if let Some(origin) = self.origins.get(name) {
            stats.dds_origin[..origin.len()].copy_from_slice(origin.as_bytes());
        }
    }

    fn fail_with(
        &self,
        cmd: &mut truenas_zfs_ioctl::testing::ZfsCmd,
        dst: &mut [u8],
        errors: &NvList,
    ) -> Result<(), Errno> {
        let Some(first) = errors.iter().next() else {
            return Ok(());
        };
        let NvValue::Int32(errno) = first.value() else {
            panic!("an errno")
        };
        put_nvlist(cmd, dst, errors)?;
        Err(Errno(*errno))
    }
}

fn renamed_sources(props: &NvList, moved: &impl Fn(&str) -> Option<String>) -> NvList {
    let mut out = NvList::new();
    for pair in props.iter() {
        let value = match pair.value() {
            NvValue::Nvlist(entry) => {
                let mut renamed = NvList::new();
                for inner in entry.iter() {
                    let name = inner.name_str().unwrap();
                    match inner.value() {
                        NvValue::String(source) if name == "source" => {
                            let source = source.to_str().unwrap();
                            renamed
                                .push_string(name, &moved(source).unwrap_or_else(|| source.to_owned()))
                                .unwrap();
                        }
                        other => renamed.push(name, other.clone()).unwrap(),
                    }
                }
                NvValue::Nvlist(renamed)
            }
            other => other.clone(),
        };
        out.push(pair.name_str().unwrap(), value).unwrap();
    }
    out
}

fn checksummed(input: &mut impl Read, mut len: u64, checksum: &mut Fletcher4, swapped: bool) -> Result<(), Errno> {
    let mut part = [0; 4096];
    while len > 0 {
        let n = len.min(part.len() as u64) as usize;
        input
            .read_exact(&mut part[..n])
            .map_err(|_| Errno::ZFS_ERR_STREAM_TRUNCATED)?;
        checksum.update(&part[..n], swapped);
        len -= n as u64;
    }
    Ok(())
}

fn read_to_end_record(input: &mut impl Read, read: &ReadBegin) -> Result<(), Errno> {
    let mut checksum = read.checksum;
    checksummed(input, u64::from(read.begin.payload_len), &mut checksum, read.swapped)?;
    loop {
        let mut record = [0; REPLAY_RECORD_LEN];
        input
            .read_exact(&mut record)
            .map_err(|_| Errno::ZFS_ERR_STREAM_TRUNCATED)?;
        if let Some(end) = end_checksum(&record, read.swapped) {
            return if end == checksum { Ok(()) } else { Err(Errno::ECKSUM) };
        }
        let len = payload_len(&record, read.swapped).map_err(|_| Errno::EINVAL)?;
        checksum.update(&record, read.swapped);
        checksummed(input, len.unwrap_or_default(), &mut checksum, read.swapped)?;
    }
}

pub(crate) fn config(top_level: Vec<NvList>) -> NvList {
    let mut root = NvList::new();
    root.push_string("type", "root").unwrap();
    root.push("children", top_level).unwrap();
    let mut config = NvList::new();
    config.push_string("name", "tank").unwrap();
    config.push("pool_guid", 1u64).unwrap();
    config.push("state", 0u64).unwrap();
    config.push("version", 5000u64).unwrap();
    config.push("vdev_tree", root).unwrap();
    config
}

pub(crate) fn guid(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3)
    })
}

pub(crate) fn kernel(model: Model) -> (Zfs, Arc<Mutex<Model>>) {
    let model = Arc::new(Mutex::new(model));
    let shared = Arc::clone(&model);
    let zfs = Zfs::fake_logging(Some("p: "), move |ioc, cmd, src, dst| {
        let sent = if src.is_empty() {
            NvList::new()
        } else {
            NvList::unpack(src).unwrap()
        };
        let mut model = shared.lock().unwrap();
        model.sent.push((ioc, name(cmd), sent.clone()));
        if matches!(ioc, Ioc::ObjsetStats | Ioc::DatasetListNext | Ioc::SnapshotListNext) {
            model.listed.push((ioc, name(cmd), cmd.zc_simple != 0));
        }
        if ioc == Ioc::SetProp {
            model.set_received.push((name(cmd), cmd.zc_cookie != 0));
        }
        let handled = model.handle(ioc, cmd, &sent, dst);
        let stream = match (ioc, &handled) {
            (Ioc::SendNew, Ok(())) => model.stream_of(&name(cmd), &sent),
            _ => None,
        };
        if let Some((fd, _)) = &stream {
            model.send_pipes.push(pipe_size_of(*fd).ok());
        }
        if ioc == Ioc::SendNew {
            model.sends_block_broken_pipe.push(broken_pipe_blocked());
            let held = model.cleanup.is_some_and(|(fd, inode)| inode_of(fd) == Some(inode));
            model.sends_held.push(held);
        }
        let fails_after = model.send_fails_after;
        let cancel_after = model.cancel_after.clone();
        drop(model);
        if let Some((fd, stream)) = stream {
            let len = fails_after.map_or(stream.len(), |(_, len)| len.min(stream.len()));
            let mut out = file_of(fd).map_err(|_| Errno::EBADF)?;
            let write = |out: &mut std::fs::File, part: &[u8]| {
                out.write_all(part)
                    .map_err(|e| Errno(e.raw_os_error().unwrap_or(Errno::EIO.0)))
            };
            let at = cancel_after.as_ref().map_or(0, |(at, _)| (*at).min(len));
            write(&mut out, &stream[..at])?;
            if let Some((_, cancel)) = &cancel_after {
                cancel.cancel();
            }
            write(&mut out, &stream[at..len])?;
            if let Some((errno, _)) = fails_after {
                return Err(errno);
            }
        }
        handled
    });
    (zfs, model)
}

fn inode_of(fd: i32) -> Option<u64> {
    let file = std::fs::metadata(format!("/proc/self/fd/{fd}")).ok()?;
    Some(file.ino())
}

pub(crate) fn state(model: &Arc<Mutex<Model>>) -> MutexGuard<'_, Model> {
    model.lock().unwrap()
}

pub(crate) fn mounts_in_the_way(refused: Result<(), Error>) -> Vec<String> {
    match refused {
        Err(Error::ResourceRefused {
            reason: ResourceRefusal::Mounted(points),
            ..
        }) => points.iter().map(|point| point.display().to_string()).collect(),
        other => panic!("{other:?}"),
    }
}

pub(crate) fn names(set: &NvList) -> Vec<String> {
    set.iter().map(|pair| pair.name_str().unwrap().to_owned()).collect()
}

pub(crate) fn substream_begin(to_name: &str, objset_type: u32, to_guid: u64, from_guid: u64) -> Begin {
    Begin {
        header_type: SUBSTREAM,
        features: StreamFeatures::empty(),
        creation_time: 0,
        objset_type,
        flags: 0,
        to_guid,
        from_guid,
        to_name: to_name.to_owned(),
        payload_len: 0,
    }
}

pub(crate) fn reason(e: Error) -> ReplicationError {
    match e {
        Error::Replication { reason, .. } => reason,
        e => panic!("{e:?}"),
    }
}
