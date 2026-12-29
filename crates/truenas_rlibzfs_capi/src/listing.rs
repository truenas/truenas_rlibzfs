// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! The listings, which C opens, reads and closes like a directory.

use std::fmt;
use std::sync::Arc;

use truenas_rlibzfs::{Error, Zfs};

use crate::block::Owned;
use crate::call::Fail;
use crate::give::Give;
use crate::handle::{handle, rlibzfs};
use crate::take::required;

/// An iterator of the library, the item that it is at, and the library itself, so that closing the handle first is no
/// mistake.
pub(crate) struct Listing<I, R: Give> {
    /// Borrows from `zfs`, so it is dropped before it.
    items: I,
    item: Option<Owned<R::C>>,
    zfs: Arc<Zfs>,
}

impl<I: Iterator<Item = Result<R, Error>>, R: Give> Listing<I, R> {
    /// # Safety
    ///
    /// `zfs` is NULL or a handle that is not closed during the call.
    pub(crate) unsafe fn open(
        zfs: *const rlibzfs,
        open: impl FnOnce(&'static Zfs) -> Result<I, Fail>,
    ) -> Result<Self, Fail> {
        // SAFETY: as the caller says.
        let zfs = Arc::clone(&unsafe { handle(zfs) }?.zfs);
        // SAFETY: the listing holds the library for longer than the iterator, which alone gets the reference.
        let library: &'static Zfs = unsafe { &*Arc::as_ptr(&zfs) };
        Ok(Self {
            items: open(library)?,
            item: None,
            zfs,
        })
    }

    /// The iterator, for what it does besides returning items.
    pub(crate) fn items(&mut self) -> &mut I {
        &mut self.items
    }

    /// The next item, which replaces the one before it, or `None` at the end.
    pub(crate) fn read(&mut self) -> Result<Option<*mut R::C>, Fail> {
        self.item = None;
        let Some(next) = self.items.next() else {
            return Ok(None);
        };
        let next = next?;
        let item = self.item.insert(Owned::new(|arena| next.give(arena)));
        Ok(Some(item.as_ptr().cast_mut()))
    }
}

impl<I, R: Give> fmt::Debug for Listing<I, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Listing")
            .field("zfs", &self.zfs)
            .finish_non_exhaustive()
    }
}

/// The listing that C passes.
///
/// # Safety
///
/// `list` is NULL or a listing that is not closed, and that nothing else uses for as long as the reference is used.
pub(crate) unsafe fn listing<'a, L>(list: *mut L) -> Result<&'a mut L, Fail> {
    // SAFETY: as the caller says.
    required(unsafe { list.as_mut() }).map_err(|fail| fail.at("list"))
}

#[cfg(test)]
mod tests;
