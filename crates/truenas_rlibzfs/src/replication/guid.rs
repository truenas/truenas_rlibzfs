// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_zfs_ioctl::{DatasetListArgs, ObjsetMask, ObjsetType, SnapshotListArgs};

use crate::error::Error;
use crate::props::ZfsTypes;
use crate::resource::name::name_error;
use crate::zfs::Zfs;

enum Visit {
    Found(String),
    Skipped,
    NotFound,
}

#[derive(Clone, Copy)]
struct Search<'a> {
    guid: u64,
    bookmarks: bool,
    skip: Option<&'a str>,
}

impl Zfs {
    /// The name of the filesystem, volume or snapshot with `guid` nearest `parent`, as `guid_to_name` finds it
    /// (`lib/libzfs/libzfs_sendrecv.c`).
    pub(crate) fn guid_to_name(&self, parent: &str, guid: u64) -> Result<Option<String>, Error> {
        self.search_guid(parent, guid, false)
    }

    pub(crate) fn guid_to_name_or_bookmark(&self, parent: &str, guid: u64) -> Result<Option<String>, Error> {
        self.search_guid(parent, guid, true)
    }

    fn search_guid(&self, parent: &str, guid: u64, bookmarks: bool) -> Result<Option<String>, Error> {
        if guid == 0 {
            return Ok(None);
        }
        let mut pname = parent.rsplit_once('@').map_or(parent, |(fs, _)| fs).to_owned();
        let mut skip: Option<String> = None;
        loop {
            if let Some((own, kind)) = self.guid_and_kind(&pname)? {
                let search = Search {
                    guid,
                    bookmarks,
                    skip: skip.as_deref(),
                };
                let found = match self.visit_for_guid(&pname, own, kind, search)? {
                    Visit::Found(name) => Some(name),
                    Visit::Skipped => self.beneath_for_guid(&pname, kind, search)?,
                    Visit::NotFound => None,
                };
                if found.is_some() {
                    return Ok(found);
                }
                skip = pname.rsplit_once('/').map(|(_, last)| last.to_owned());
            }
            match pname.rfind('/') {
                Some(at) => pname.truncate(at),
                None => return Ok(None),
            }
        }
    }

    fn guid_and_kind(&self, name: &str) -> Result<Option<(u64, ObjsetType)>, Error> {
        if name_error(
            name,
            ZfsTypes::FILESYSTEM | ZfsTypes::VOLUME | ZfsTypes::SNAPSHOT,
            false,
        )
        .is_some()
        {
            return Ok(None);
        }
        Ok(self
            .objset_if_any(name, ObjsetMask::empty())?
            .map(|objset| (objset.stats.guid, objset.stats.objset_type)))
    }

    fn visit_for_guid(&self, name: &str, own: u64, kind: ObjsetType, search: Search<'_>) -> Result<Visit, Error> {
        let last = name.rsplit_once('/').map(|(_, last)| last);
        if search.skip.is_some() && last.is_some() && last == search.skip {
            return Ok(Visit::Skipped);
        }
        if own == search.guid {
            return Ok(Visit::Found(name.to_owned()));
        }
        Ok(match self.beneath_for_guid(name, kind, search)? {
            Some(found) => Visit::Found(found),
            None => Visit::NotFound,
        })
    }

    fn beneath_for_guid(&self, name: &str, kind: ObjsetType, search: Search<'_>) -> Result<Option<String>, Error> {
        if name.contains('@') {
            return Ok(None);
        }
        for snapshot in self.device().snapshot_list(&SnapshotListArgs {
            dataset: name,
            want: ObjsetMask::empty(),
            min_txg: None,
            max_txg: None,
        })? {
            let snapshot = snapshot?;
            let visit = self.visit_for_guid(&snapshot.name, snapshot.stats.guid, snapshot.stats.objset_type, search)?;
            if let Visit::Found(found) = visit {
                return Ok(Some(found));
            }
        }
        if kind == ObjsetType::Filesystem {
            for child in self.device().dataset_list(&DatasetListArgs {
                parent: name,
                want: ObjsetMask::empty(),
            })? {
                let child = child?;
                let visit = self.visit_for_guid(&child.name, child.stats.guid, child.stats.objset_type, search)?;
                if let Visit::Found(found) = visit {
                    return Ok(Some(found));
                }
            }
        }
        if search.bookmarks {
            for (bookmark, guid) in self.bookmark_numbers(name, "guid")? {
                if guid == search.guid {
                    return Ok(Some(bookmark));
                }
            }
        }
        Ok(None)
    }
}
