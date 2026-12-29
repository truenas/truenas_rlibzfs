// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::ioc::Ioc;
use crate::snapshot::create::{name_set, pool_of};

/// What [`ZfsDevice::bookmarks`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BookmarksArgs<'a> {
    /// The filesystem or volume whose bookmarks are listed.
    pub dataset: &'a str,
    /// The properties wanted of each bookmark, such as `guid`, `createtxg` and `redact_snaps`
    /// (`dsl_get_bookmarks_impl`, `module/zfs/dsl_bookmark.c`).
    pub props: &'a [&'a str],
}

/// What [`ZfsDevice::destroy_bookmarks`] destroys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DestroyBookmarksArgs<'a> {
    /// The full names of the bookmarks, all in one pool.
    pub bookmarks: &'a [&'a str],
}

impl ZfsDevice {
    /// Destroys bookmarks in one transaction group, all of them or none, skipping those that do not exist
    /// (`ZFS_IOC_DESTROY_BOOKMARKS`; `dsl_bookmark_destroy`, `module/zfs/dsl_bookmark.c`). An empty list destroys
    /// nothing and sends nothing.
    ///
    /// # Errors
    ///
    /// [`Error::ItemsFailed`] with each bookmark that could not be destroyed, such as `EBUSY` for one whose redaction
    /// list a send is reading, with none destroyed. [`Error::Failed`] with `EXDEV` for names in more than one pool,
    /// `EINVAL` for a name without `#`, and `EPERM` without the permission.
    pub fn destroy_bookmarks(&self, args: &DestroyBookmarksArgs<'_>) -> Result<(), Error> {
        let Some(first) = args.bookmarks.first() else {
            return Ok(());
        };
        let list = name_set(args.bookmarks)?;
        self.kernel
            .new_style(Ioc::DestroyBookmarks, pool_of(first), &list)
            .map(drop)
    }

    /// The bookmarks of a filesystem or volume, each named by what follows the `#`, as a list of the properties
    /// asked for, each a nested list holding its `value` (`ZFS_IOC_GET_BOOKMARKS`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no dataset has the name, and with `EINVAL` for a snapshot.
    pub fn bookmarks(&self, args: &BookmarksArgs<'_>) -> Result<NvList, Error> {
        let mut list = NvList::new();
        for prop in args.props {
            list.push(prop, NvValue::Boolean)
                .map_err(|_| Error::BadName((*prop).to_owned()))?;
        }
        self.kernel.new_style(Ioc::GetBookmarks, args.dataset, &list)
    }

    /// The properties of one bookmark, `DATASET#BOOKMARK`, each a nested list holding its `value`
    /// (`ZFS_IOC_GET_BOOKMARK_PROPS`). The kernel leaves out the redaction properties, which only
    /// [`ZfsDevice::bookmarks`] returns.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when there is no such bookmark.
    pub fn bookmark_props(&self, bookmark: &str) -> Result<NvList, Error> {
        self.kernel.new_style(Ioc::GetBookmarkProps, bookmark, &NvList::new())
    }
}
