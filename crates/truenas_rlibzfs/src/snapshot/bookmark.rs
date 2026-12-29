// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{BookmarksArgs, Ioc};

use crate::error::Error;
use crate::props::prop_number;
use crate::zfs::Zfs;

const BOOKMARK_PROPS: [&str; 9] = [
    "guid",
    "createtxg",
    "creation",
    "ivsetguid",
    "referenced",
    "logicalreferenced",
    "refcompressratio",
    "redact_snaps",
    "redact_complete",
];

/// A bookmark: what a filesystem's or volume's snapshot was, kept after the snapshot's data is gone, so that an
/// incremental send can start from it.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bookmark {
    /// The full name, `RESOURCE#BOOKMARK`.
    pub name: String,
    /// The GUID of the snapshot it was made from (`guid`).
    pub guid: u64,
    /// The transaction group the snapshot was made in (`createtxg`).
    pub createtxg: u64,
    /// When the snapshot was made, in seconds since the epoch (`creation`).
    pub creation: u64,
    /// The GUID of the snapshot's IV set, or 0 when it is not encrypted (`ivsetguid`).
    pub ivset_guid: u64,
    /// The space the snapshot referenced, which bookmarks made with `bookmark_written` record (`referenced`).
    pub referenced: Option<u64>,
    /// The logical space the snapshot referenced, recorded with [`Bookmark::referenced`] (`logicalreferenced`).
    pub logical_referenced: Option<u64>,
    /// The snapshot's compression ratio in hundredths, recorded with [`Bookmark::referenced`] (`refcompressratio`).
    pub compress_ratio: Option<u64>,
    /// The GUIDs of the snapshots a redaction bookmark redacts with (`redact_snaps`).
    pub redact_snaps: Option<Vec<u64>>,
    /// Whether a redaction bookmark's redaction finished (`redact_complete`).
    pub redact_complete: Option<bool>,
}

impl Bookmark {
    fn new(ioc: Ioc, name: String, props: &NvList) -> Result<Self, Error> {
        let bad = || Error::BadReply {
            ioc,
            what: "a bookmark property of the wrong type",
        };
        let mut out = Self {
            name,
            ..Self::default()
        };
        let (mut guid, mut createtxg, mut creation, mut ivset_guid) = (None, None, None, None);
        for pair in props {
            let NvValue::Nvlist(prop) = pair.value() else {
                return Err(bad());
            };
            let value = prop.get("value").ok_or_else(bad)?;
            let number = || match value {
                NvValue::Uint64(n) => Ok(*n),
                _ => Err(bad()),
            };
            match pair.name().to_bytes() {
                b"guid" => guid = Some(number()?),
                b"createtxg" => createtxg = Some(number()?),
                b"creation" => creation = Some(number()?),
                b"ivsetguid" => ivset_guid = Some(number()?),
                b"referenced" => out.referenced = Some(number()?),
                b"logicalreferenced" => out.logical_referenced = Some(number()?),
                b"refcompressratio" => out.compress_ratio = Some(number()?),
                b"redact_snaps" => match value {
                    NvValue::Uint64Array(guids) => out.redact_snaps = Some(guids.clone()),
                    _ => return Err(bad()),
                },
                b"redact_complete" => match value {
                    NvValue::BooleanValue(done) => out.redact_complete = Some(*done),
                    _ => return Err(bad()),
                },
                _ => {}
            }
        }
        let missing = || Error::BadReply {
            ioc,
            what: "a bookmark without its GUID or creation",
        };
        out.guid = guid.ok_or_else(missing)?;
        out.createtxg = createtxg.ok_or_else(missing)?;
        out.creation = creation.ok_or_else(missing)?;
        out.ivset_guid = ivset_guid.unwrap_or(0);
        Ok(out)
    }
}

impl Zfs {
    /// The bookmarks of a filesystem or volume, in order of creation (`ZFS_IOC_GET_BOOKMARKS`).
    ///
    /// # Errors
    ///
    /// [`Error::Ioctl`] with `ENOENT` when no resource has the name, and with `EINVAL` for a snapshot.
    pub fn bookmarks(&self, resource: &str) -> Result<Vec<Bookmark>, Error> {
        let ioc = Ioc::GetBookmarks;
        let list = self.device().bookmarks(&BookmarksArgs {
            dataset: resource,
            props: &BOOKMARK_PROPS,
        })?;
        list.iter()
            .map(|pair| {
                let (Some(short), NvValue::Nvlist(props)) = (pair.name_str(), pair.value()) else {
                    return Err(Error::BadReply {
                        ioc,
                        what: "a bookmark that is not a UTF-8 name and a list",
                    });
                };
                Bookmark::new(ioc, format!("{resource}#{short}"), props)
            })
            .collect()
    }

    pub(crate) fn bookmark_numbers(&self, resource: &str, prop: &str) -> Result<Vec<(String, u64)>, Error> {
        let list = self.device().bookmarks(&BookmarksArgs {
            dataset: resource,
            props: &[prop],
        })?;
        list.iter()
            .map(|pair| {
                let number = match pair.value() {
                    NvValue::Nvlist(props) => prop_number(props, prop),
                    _ => None,
                };
                match (pair.name_str(), number) {
                    (Some(short), Some(number)) => Ok((format!("{resource}#{short}"), number)),
                    _ => Err(Error::BadReply {
                        ioc: Ioc::GetBookmarks,
                        what: "a bookmark that is not a UTF-8 name and the number asked for",
                    }),
                }
            })
            .collect()
    }

    /// One bookmark, `RESOURCE#BOOKMARK` (`ZFS_IOC_GET_BOOKMARK_PROPS`). The kernel leaves out the redaction fields,
    /// which only [`Zfs::bookmarks`] has.
    ///
    /// # Errors
    ///
    /// [`Error::Ioctl`] with `ENOENT` when there is no such bookmark.
    pub fn bookmark(&self, name: &str) -> Result<Bookmark, Error> {
        let ioc = Ioc::GetBookmarkProps;
        let list = self.device().bookmark_props(name)?;
        Bookmark::new(ioc, name.to_owned(), &list)
    }
}
