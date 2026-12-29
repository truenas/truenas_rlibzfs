// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::{BTreeMap, HashMap};
use std::io::Read;

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{
    DatasetListArgs, Errno, Error as IoctlError, Ioc, Objset, ObjsetMask, ObjsetStatsArgs, ObjsetType, PropertyType,
    SnapshotListArgs,
};

use super::error::{ReplicationError, StreamError};
use super::send::MAX_HEADER_LEN;
use super::stream::{Fletcher4, ReadBegin, read_full};
use crate::error::Error;
use crate::props::{ZfsProp, is_user_prop, prop_string};
use crate::resource::encryption::encrypted_in;
use crate::zfs::Zfs;

/// Reads the header that follows the begin record of a compound stream, as `zfs_receive_package` reads it. The
/// checksum that comes with it is that of the stream so far, which the end record after the header is checked against.
pub(crate) fn read_compound_header(
    input: &mut impl Read,
    first: &ReadBegin,
) -> Result<(Option<StreamHeader>, Fletcher4), ReplicationError> {
    let len = first.begin.payload_len;
    if len as usize > MAX_HEADER_LEN {
        return Err(StreamError::HeaderTooLarge(len).into());
    }
    let mut payload = vec![0; len as usize];
    read_full(input, &mut payload)?;
    let mut checksum = first.checksum;
    checksum.update(&payload, first.swapped);
    let header = match len {
        0 => None,
        _ => {
            let list = NvList::unpack(&payload).map_err(|_| StreamError::BadHeader("an unreadable list"))?;
            Some(StreamHeader::parse(&list)?)
        }
    };
    Ok((header, checksum))
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TreeFs {
    pub(crate) name: String,
    pub(crate) guid: u64,
    pub(crate) creation_txg: u64,
    pub(crate) origin: Option<String>,
    pub(crate) volume: bool,
    pub(crate) props: NvList,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TreeSnap {
    pub(crate) name: String,
    pub(crate) guid: u64,
    pub(crate) creation_txg: u64,
    pub(crate) props: NvList,
}

fn absent(e: IoctlError) -> Result<(), Error> {
    match e.errno() {
        Some(Errno::ENOENT) => Ok(()),
        _ => match e {
            IoctlError::BadName { .. } => Ok(()),
            e => Err(e.into()),
        },
    }
}

fn tree_fs(objset: Objset) -> Result<Option<TreeFs>, Error> {
    let volume = match objset.stats.objset_type {
        _ if objset.stats.is_snapshot => return Ok(None),
        ObjsetType::Filesystem => false,
        ObjsetType::Volume => true,
        ObjsetType::Other(_) => return Ok(None),
    };
    Ok(Some(TreeFs {
        props: objset.props.ok_or(Error::BadReply {
            ioc: Ioc::ObjsetStats,
            what: "no properties",
        })?,
        name: objset.name,
        guid: objset.stats.guid,
        creation_txg: objset.stats.creation_txg,
        origin: objset.stats.origin,
        volume,
    }))
}

fn tree_snap(objset: Objset, props: bool) -> Result<TreeSnap, Error> {
    Ok(TreeSnap {
        props: match objset.props {
            Some(list) => list,
            None if !props => NvList::new(),
            None => {
                return Err(Error::BadReply {
                    ioc: Ioc::SnapshotListNext,
                    what: "no properties",
                });
            }
        },
        name: objset.name,
        guid: objset.stats.guid,
        creation_txg: objset.stats.creation_txg,
    })
}

impl Zfs {
    pub(crate) fn filesystem(&self, name: &str) -> Result<Option<TreeFs>, Error> {
        match self.device().objset_stats(&ObjsetStatsArgs {
            name,
            want: ObjsetMask::PROPS,
        }) {
            Ok(objset) => tree_fs(objset),
            Err(e) => absent(e).map(|()| None),
        }
    }

    pub(crate) fn children(&self, fs: &TreeFs) -> Result<Vec<TreeFs>, Error> {
        if fs.volume {
            return Ok(Vec::new());
        }
        let list = self.device().dataset_list(&DatasetListArgs {
            parent: &fs.name,
            want: ObjsetMask::PROPS,
        })?;
        let mut children = Vec::new();
        for child in list {
            children.extend(tree_fs(child?)?);
        }
        Ok(children)
    }

    pub(crate) fn snapshots_between(
        &self,
        fs: &str,
        min_txg: u64,
        max_txg: u64,
        props: bool,
    ) -> Result<Vec<TreeSnap>, Error> {
        let list = self.device().snapshot_list(&SnapshotListArgs {
            dataset: fs,
            want: if props { ObjsetMask::PROPS } else { ObjsetMask::empty() },
            min_txg: (min_txg != 0).then_some(min_txg),
            max_txg: (max_txg != 0).then_some(max_txg),
        })?;
        list.map(|snap| tree_snap(snap?, props)).collect()
    }

    pub(crate) fn snapshot_stats(&self, name: &str) -> Result<Option<(u64, u64)>, Error> {
        match self.device().objset_stats(&ObjsetStatsArgs {
            name,
            want: ObjsetMask::empty(),
        }) {
            Ok(objset) if objset.stats.is_snapshot => Ok(Some((objset.stats.guid, objset.stats.creation_txg))),
            Ok(_) => Ok(None),
            Err(e) => absent(e).map(|()| None),
        }
    }

    pub(crate) fn snapshot(&self, name: &str) -> Result<Option<TreeSnap>, Error> {
        match self.device().objset_stats(&ObjsetStatsArgs {
            name,
            want: ObjsetMask::PROPS,
        }) {
            Ok(objset) if objset.stats.is_snapshot => tree_snap(objset, true).map(Some),
            Ok(_) => Ok(None),
            Err(e) => absent(e).map(|()| None),
        }
    }

    pub(crate) fn origin(&self, name: &str) -> Result<Option<String>, Error> {
        match self.device().objset_stats(&ObjsetStatsArgs {
            name,
            want: ObjsetMask::empty(),
        }) {
            Ok(objset) if objset.stats.is_snapshot || matches!(objset.stats.objset_type, ObjsetType::Other(_)) => {
                Ok(None)
            }
            Ok(objset) => Ok(objset.stats.origin),
            Err(e) => absent(e).map(|()| None),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StreamFs {
    pub(crate) guid: u64,
    pub(crate) name: String,
    pub(crate) parent_from: u64,
    pub(crate) origin: Option<u64>,
    pub(crate) props: Option<NvList>,
    pub(crate) encryption_root: bool,
    pub(crate) snaps: Vec<(String, u64)>,
    pub(crate) snapprops: Vec<(String, NvList)>,
    pub(crate) snapholds: Option<NvList>,
    pub(crate) origin_name: Option<String>,
    pub(crate) listed: Vec<(String, u64)>,
}

impl StreamFs {
    pub(crate) fn snapprops(&self, snapshot: &str) -> Option<&NvList> {
        self.snapprops
            .iter()
            .find(|(name, _)| name == snapshot)
            .map(|(_, props)| props)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Gather<'a> {
    pub(crate) fs: &'a str,
    pub(crate) from: Option<&'a str>,
    pub(crate) to: Option<&'a str>,
    pub(crate) recursive: bool,
    pub(crate) raw: bool,
    pub(crate) doall: bool,
    pub(crate) replicate: bool,
    pub(crate) props: bool,
    pub(crate) snapshot_props: bool,
}

struct State<'a> {
    args: &'a Gather<'a>,
    parent_from: u64,
    to_txg: u64,
    seen_from: bool,
    seen_to: bool,
    out: Vec<StreamFs>,
}

pub(crate) fn txg_of(tree: &Zfs, fs: &str, snapshot: Option<&str>) -> Result<u64, Error> {
    match snapshot {
        Some(snapshot) if !snapshot.is_empty() => Ok(tree
            .snapshot_stats(&format!("{fs}@{snapshot}"))?
            .map_or(0, |(_, txg)| txg)),
        _ => Ok(0),
    }
}

/// Gathers the filesystems and volumes of a compound stream's header, as `gather_nvlist` and `send_iterate_fs` do.
pub(crate) fn gather(tree: &Zfs, args: &Gather<'_>) -> Result<Vec<StreamFs>, Error> {
    let top = tree.filesystem(args.fs)?.ok_or_else(|| {
        Error::Ioctl(IoctlError::Failed {
            ioc: Ioc::ObjsetStats,
            errno: Errno::ENOENT,
        })
    })?;
    let mut state = State {
        args,
        parent_from: 0,
        to_txg: 0,
        seen_from: false,
        seen_to: false,
        out: Vec::new(),
    };
    gather_fs(tree, top, &mut state)?;
    Ok(state.out)
}

fn gather_fs(tree: &Zfs, fs: TreeFs, state: &mut State<'_>) -> Result<(), Error> {
    let saved = (state.parent_from, state.to_txg);
    let result = gather_fs_inner(tree, fs, state);
    (state.parent_from, state.to_txg) = saved;
    result
}

fn gather_fs_inner(tree: &Zfs, fs: TreeFs, state: &mut State<'_>) -> Result<(), Error> {
    let args = state.args;
    let parent_from = state.parent_from;
    let from_txg = txg_of(tree, &fs.name, args.from)?;
    let to_txg = txg_of(tree, &fs.name, args.to)?;
    if to_txg != 0 {
        state.to_txg = to_txg;
    }
    if let Some(to) = args.to
        && to_txg == 0
    {
        if state.to_txg != 0 && fs.creation_txg > state.to_txg {
            return Ok(());
        }
        return Err(Error::Replication {
            resource: format!("{}@{to}", args.fs),
            reason: ReplicationError::MissingSnapshot(format!("{}@{to}", fs.name)),
        });
    }
    let origin = match &fs.origin {
        Some(origin) => Some(
            tree.snapshot_stats(origin)?
                .ok_or_else(|| {
                    Error::Ioctl(IoctlError::Failed {
                        ioc: Ioc::ObjsetStats,
                        errno: Errno::ENOENT,
                    })
                })?
                .0,
        ),
        None => None,
    };
    let props = if args.props || args.recursive {
        Some(sendable_props(&fs.props, &fs.name, false)?)
    } else {
        None
    };
    let mut encryption_root = false;
    if encrypted_in(&fs.props) {
        encryption_root = prop_string(&fs.props, "encryptionroot") == Some(fs.name.as_str());
        if !args.raw {
            return Err(Error::Replication {
                resource: format!("{}@{}", args.fs, args.to.unwrap_or_default()),
                reason: ReplicationError::NeedsRaw(fs.name),
            });
        }
    }
    state.parent_from = 0;
    let mut snaps = Vec::new();
    let mut snapprops = Vec::new();
    let mut listed = Vec::new();
    if args.doall || args.replicate || args.to.is_none() {
        let min = if args.replicate { 0 } else { from_txg };
        let max = if args.replicate { 0 } else { to_txg };
        let sorted: BTreeMap<u64, TreeSnap> = tree
            .snapshots_between(&fs.name, min, max, args.snapshot_props)?
            .into_iter()
            .map(|snap| (snap.creation_txg, snap))
            .collect();
        for snap in sorted.into_values() {
            gather_snap(&snap, state, &mut snaps, &mut snapprops)?;
            if args.replicate {
                listed.push((snap.name, snap.guid));
            }
        }
    } else {
        if args.from.is_some() {
            state.seen_from = true;
        }
        let to = format!("{}@{}", fs.name, args.to.unwrap_or_default());
        if let Some(snap) = tree.snapshot(&to)? {
            gather_snap(&snap, state, &mut snaps, &mut snapprops)?;
        }
    }
    state.out.push(StreamFs {
        guid: fs.guid,
        name: fs.name.clone(),
        parent_from,
        origin,
        props,
        encryption_root,
        snaps,
        snapprops,
        snapholds: None,
        origin_name: fs.origin.clone(),
        listed,
    });
    if args.recursive {
        for child in tree.children(&fs)? {
            gather_fs(tree, child, state)?;
        }
    }
    Ok(())
}

fn gather_snap(
    snap: &TreeSnap,
    state: &mut State<'_>,
    snaps: &mut Vec<(String, u64)>,
    snapprops: &mut Vec<(String, NvList)>,
) -> Result<(), Error> {
    let args = state.args;
    let short = snap.name.rsplit_once('@').map_or("", |(_, short)| short);
    let is_from = args.from == Some(short);
    let is_to = args.to == Some(short);
    if state.to_txg != 0 && snap.creation_txg > state.to_txg {
        return Ok(());
    }
    snaps.push((short.to_owned(), snap.guid));
    if is_from || (state.parent_from == 0 && is_to) {
        state.parent_from = snap.guid;
    }
    if !args.recursive {
        if args.doall && args.from.is_none() && !state.seen_from {
            state.seen_from = true;
        }
        if !state.seen_from && is_from {
            state.seen_from = true;
            return Ok(());
        }
        if (state.seen_to || !state.seen_from) && !(is_to && args.from.is_none()) {
            return Ok(());
        }
        if is_to {
            state.seen_to = true;
        }
    }
    if args.snapshot_props {
        snapprops.push((short.to_owned(), sendable_props(&snap.props, &snap.name, true)?));
    }
    Ok(())
}

fn bad_props() -> Error {
    Error::BadReply {
        ioc: Ioc::ObjsetStats,
        what: "a property that is not a list of its value and source",
    }
}

/// The type of a property that a stream carries. Hidden ones count, and only `iscsioptions` and `stmf_sbd_lu` of those
/// can be set.
fn sendable_type(name: &str) -> Option<PropertyType> {
    if is_user_prop(name) {
        return Some(PropertyType::String);
    }
    match ZfsProp::from_name(name) {
        Some(prop) if !prop.desc().readonly() => Some(prop.desc().prop_type),
        Some(_) => None,
        None => matches!(name, "iscsioptions" | "stmf_sbd_lu").then_some(PropertyType::String),
    }
}

/// The properties of `props` that a stream carries (`send_iterate_prop`).
pub(crate) fn sendable_props(props: &NvList, name: &str, snapshot: bool) -> Result<NvList, Error> {
    let mut out = NvList::new();
    for pair in props.iter() {
        let Some(prop) = pair.name_str() else {
            continue;
        };
        let Some(kind) = sendable_type(prop) else {
            continue;
        };
        let NvValue::Nvlist(entry) = pair.value() else {
            return Err(bad_props());
        };
        let space_limit = matches!(prop, "quota" | "reservation" | "refquota" | "refreservation");
        if space_limit && snapshot {
            continue;
        }
        match entry.get("source") {
            Some(NvValue::String(source)) => {
                if source.as_bytes() != name.as_bytes() && source.as_bytes() != b"$recvd" {
                    continue;
                }
            }
            _ if !space_limit => continue,
            _ => {}
        }
        let value = match (kind, entry.get("value")) {
            (PropertyType::String, Some(value @ NvValue::String(_)))
            | (PropertyType::Number | PropertyType::Index, Some(value @ NvValue::Uint64(_))) => value.clone(),
            _ => return Err(bad_props()),
        };
        out.push(prop, value).map_err(|_| bad_props())?;
    }
    Ok(out)
}

/// The header list of a compound stream (`send_prelim_records`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StreamHeader {
    pub(crate) from: Option<String>,
    pub(crate) to: String,
    pub(crate) recursive: bool,
    pub(crate) raw: bool,
    pub(crate) fss: Vec<StreamFs>,
}

impl StreamHeader {
    pub(crate) fn into_nvlist(self) -> NvList {
        let mut list = NvList::new();
        if let Some(from) = &self.from {
            list.push_string("fromsnap", from).expect("a snapshot name");
        }
        list.push_string("tosnap", &self.to).expect("a snapshot name");
        if !self.recursive {
            list.push("not_recursive", NvValue::Boolean).expect("a short name");
        }
        if self.raw {
            list.push("raw", NvValue::Boolean).expect("a short name");
        }
        list.push("fss", fss_list(self.fss)).expect("a short name");
        list
    }

    /// Reads a header list as `zfs_receive_package` and `fsavl_create` read it.
    pub(crate) fn parse(list: &NvList) -> Result<Self, StreamError> {
        let string = |list: &NvList, name: &'static str| match list.get(name) {
            None => Ok(None),
            Some(NvValue::String(s)) => s
                .to_str()
                .map(|s| Some(s.to_owned()))
                .map_err(|_| StreamError::BadHeader(name)),
            Some(_) => Err(StreamError::BadHeader(name)),
        };
        let mut fss = Vec::new();
        match list.get("fss") {
            None => {}
            Some(NvValue::Nvlist(entries)) => {
                for entry in entries.iter() {
                    let NvValue::Nvlist(nvfs) = entry.value() else {
                        return Err(StreamError::BadHeader("fss"));
                    };
                    let guid = entry
                        .name_str()
                        .and_then(|key| key.strip_prefix("0x"))
                        .and_then(|hex| u64::from_str_radix(hex, 16).ok())
                        .unwrap_or_default();
                    fss.push(parse_fs(guid, nvfs, &string)?);
                }
            }
            Some(_) => return Err(StreamError::BadHeader("fss")),
        }
        Ok(Self {
            from: string(list, "fromsnap")?,
            to: string(list, "tosnap")?.unwrap_or_default(),
            recursive: !list.contains("not_recursive"),
            raw: list.contains("raw"),
            fss,
        })
    }
}

type StringField = dyn Fn(&NvList, &'static str) -> Result<Option<String>, StreamError>;

fn parse_fs(guid: u64, nvfs: &NvList, string: &StringField) -> Result<StreamFs, StreamError> {
    let number = |name: &'static str| match nvfs.get(name) {
        None => Ok(None),
        Some(NvValue::Uint64(n)) => Ok(Some(*n)),
        Some(_) => Err(StreamError::BadHeader(name)),
    };
    let list = |name: &'static str| match nvfs.get(name) {
        None => Ok(None),
        Some(NvValue::Nvlist(list)) => Ok(Some(list)),
        Some(_) => Err(StreamError::BadHeader(name)),
    };
    let snaps = list("snaps")?
        .ok_or(StreamError::BadHeader("snaps"))?
        .iter()
        .map(|pair| match (pair.name_str(), pair.value()) {
            (Some(name), NvValue::Uint64(guid)) => Ok((name.to_owned(), *guid)),
            _ => Err(StreamError::BadHeader("snaps")),
        })
        .collect::<Result<_, _>>()?;
    let snapprops = list("snapprops")?
        .into_iter()
        .flatten()
        .map(|pair| match (pair.name_str(), pair.value()) {
            (Some(name), NvValue::Nvlist(props)) => Ok((name.to_owned(), props.clone())),
            _ => Err(StreamError::BadHeader("snapprops")),
        })
        .collect::<Result<_, _>>()?;
    Ok(StreamFs {
        guid,
        name: string(nvfs, "name")?.ok_or(StreamError::BadHeader("name"))?,
        parent_from: number("parentfromsnap")?.unwrap_or_default(),
        origin: number("origin")?,
        props: list("props")?.cloned(),
        encryption_root: nvfs.contains("is_encroot"),
        snaps,
        snapprops,
        snapholds: list("snapholds")?.cloned(),
        origin_name: None,
        listed: Vec::new(),
    })
}

fn fss_list(fss: Vec<StreamFs>) -> NvList {
    let mut list = NvList::new();
    for fs in fss {
        let mut nvfs = NvList::new();
        nvfs.push_string("name", &fs.name).expect("a dataset name");
        nvfs.push("parentfromsnap", fs.parent_from).expect("a short name");
        if let Some(origin) = fs.origin {
            nvfs.push("origin", origin).expect("a short name");
        }
        if let Some(props) = fs.props {
            nvfs.push("props", props).expect("a short name");
        }
        if fs.encryption_root {
            nvfs.push("is_encroot", NvValue::Boolean).expect("a short name");
        }
        let mut snaps = NvList::new();
        for (name, guid) in &fs.snaps {
            snaps.push(name, *guid).expect("a snapshot name");
        }
        nvfs.push("snaps", snaps).expect("a short name");
        let mut snapprops = NvList::new();
        for (name, props) in fs.snapprops {
            snapprops.push(&name, props).expect("a snapshot name");
        }
        nvfs.push("snapprops", snapprops).expect("a short name");
        if let Some(holds) = fs.snapholds {
            nvfs.push("snapholds", holds).expect("a short name");
        }
        list.push(&format!("0x{:x}", fs.guid), nvfs).expect("a GUID");
    }
    list
}

/// The filesystems of a header by the GUID of each of their snapshots (`fsavl_create`).
pub(crate) fn by_snapshot_guid(fss: &[StreamFs]) -> HashMap<u64, (usize, &str)> {
    let mut index = HashMap::new();
    for (i, fs) in fss.iter().enumerate() {
        for (name, guid) in &fs.snaps {
            index.entry(*guid).or_insert((i, name.as_str()));
        }
    }
    index
}

#[cfg(test)]
mod tests;
