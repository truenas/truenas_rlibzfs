// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{EventRecord, EventSeek, EventStream, Ioc};

use crate::error::Error;
use crate::zfs::Zfs;

/// An event the kernel posted: a fault report, whose class starts with `ereport.`, or a notice that something
/// changed, whose class starts with `sysevent.` or `resource.`.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    /// The event's number, which counts up from 1 since the module loaded (`eid`).
    pub eid: u64,
    /// The class, such as `sysevent.fs.zfs.history_event` or `ereport.fs.zfs.checksum` (`class`).
    pub class: String,
    /// When the kernel posted it, as seconds and nanoseconds since the epoch (`time`).
    pub time: (i64, i64),
    /// How many events the stream missed just before this one, because the kernel's queue dropped them or its rate
    /// limit kept them from being posted.
    pub dropped: u64,
    /// Every pair of the event, those above among them.
    pub list: NvList,
}

/// The kernel's events, oldest first, from [`Zfs::events`], read through [`EventStream`]. Like it, the iterator ends
/// for good after its first error but `EINTR`, and after an event it cannot read.
#[derive(Debug)]
pub struct Events<'a> {
    stream: EventStream<'a>,
    failed: bool,
}

impl Events<'_> {
    /// Makes the iterator wait for the next event rather than end at the newest, as
    /// [`EventStream::set_blocking`] does.
    pub fn set_blocking(&mut self, blocking: bool) {
        self.stream.set_blocking(blocking);
    }

    /// Moves the stream (`ZFS_IOC_EVENTS_SEEK`).
    ///
    /// # Errors
    ///
    /// Those of [`EventStream::seek`].
    pub fn seek(&mut self, to: EventSeek) -> Result<(), Error> {
        Ok(self.stream.seek(to)?)
    }
}

impl Iterator for Events<'_> {
    type Item = Result<Event, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        let record = match self.stream.next()? {
            Ok(record) => record,
            Err(e) => return Some(Err(e.into())),
        };
        let item = event(record);
        self.failed = item.is_err();
        Some(item)
    }
}

fn event(record: EventRecord) -> Result<Event, Error> {
    let EventRecord { list, dropped, .. } = record;
    let bad = |what| Error::BadReply {
        ioc: Ioc::EventsNext,
        what,
    };
    let (mut eid, mut class, mut time) = (None, None, None);
    for pair in &list {
        match (pair.name().to_bytes(), pair.value()) {
            (b"eid", NvValue::Uint64(n)) => eid = Some(*n),
            (b"class", NvValue::String(text)) => class = Some(text),
            (b"time", NvValue::Int64Array(t)) if t.len() == 2 => time = Some((t[0], t[1])),
            _ => {}
        }
    }
    let eid = eid.ok_or(bad("an event without its number"))?;
    let class = class.ok_or(bad("an event without its class"))?;
    let class = class
        .to_str()
        .map_err(|_| bad("an event class that is not UTF-8"))?
        .to_owned();
    let time = time.ok_or(bad("an event without its time"))?;
    Ok(Event {
        eid,
        class,
        time,
        dropped,
        list,
    })
}

impl Zfs {
    /// A stream of the kernel's events from the oldest it keeps (`ZFS_IOC_EVENTS_NEXT`), which does not block until
    /// [`Events::set_blocking`] says to.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::events`](truenas_zfs_ioctl::ZfsDevice::events).
    pub fn events(&self) -> Result<Events<'_>, Error> {
        Ok(Events {
            stream: self.device().events()?,
            failed: false,
        })
    }
}

#[cfg(test)]
mod tests;
