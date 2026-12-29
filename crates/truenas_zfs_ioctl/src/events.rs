// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;

use crate::device::ZfsDevice;
use crate::error::{Errno, Error};
use crate::kernel::call::output;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;
use crate::kernel::sys::Device;

const ZEVENT_NONBLOCK: u64 = 1;
const ZEVENT_SEEK_START: u64 = 0;
const ZEVENT_SEEK_END: u64 = u64::MAX;
const FIRST_BUFFER: usize = 1024;

/// An event as the kernel returns it from its queue.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, PartialEq)]
pub struct EventRecord {
    /// The event's pairs, among them its number `eid`, its `class` and its `time`.
    pub list: NvList,
    /// How many events the stream missed just before this one, because the kernel's queue dropped them or its rate
    /// limit kept them from being posted.
    pub dropped: u64,
}

/// Where [`EventStream::seek`] moves a stream to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventSeek {
    /// Before the oldest event the kernel keeps.
    Start,
    /// After the newest event, so that the stream returns only events posted later.
    End,
    /// After the event with this number. The kernel takes 0 as [`EventSeek::Start`] and `u64::MAX` as
    /// [`EventSeek::End`].
    After(u64),
}

/// The kernel's events, oldest first, from [`ZfsDevice::events`].
///
/// The stream keeps its place in the kernel's queue on a `/dev/zfs` descriptor of its own (`zfs_zevent_fd_hold`,
/// `module/zfs/zfs_ioctl.c`). Unless it blocks, the iterator ends at the newest event and goes on when the kernel
/// posts more. It ends for good after its first error but `EINTR`, which a signal causes and which leaves the
/// stream's place as it was.
#[derive(Debug)]
pub struct EventStream<'a> {
    dev: &'a ZfsDevice,
    stream: Device,
    blocking: bool,
    dst: Vec<u8>,
    failed: bool,
}

impl EventStream<'_> {
    /// Makes the iterator wait for the next event rather than end at the newest. A signal ends the wait with
    /// [`Error::Failed`] and `EINTR`, and the next call waits again.
    pub fn set_blocking(&mut self, blocking: bool) {
        self.blocking = blocking;
    }

    /// Moves the stream (`ZFS_IOC_EVENTS_SEEK`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when the kernel keeps no event with the number.
    pub fn seek(&mut self, to: EventSeek) -> Result<(), Error> {
        let ioc = Ioc::EventsSeek;
        let mut input = ZfsCmd::new();
        input.zc_cleanup_fd = self.stream.fd();
        input.zc_guid = match to {
            EventSeek::Start => ZEVENT_SEEK_START,
            EventSeek::End => ZEVENT_SEEK_END,
            EventSeek::After(eid) => eid,
        };
        self.dev.legacy(ioc, &input, &[]).map(drop)
    }
}

impl Iterator for EventStream<'_> {
    type Item = Result<EventRecord, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        let ioc = Ioc::EventsNext;
        let mut input = ZfsCmd::new();
        input.zc_cleanup_fd = self.stream.fd();
        input.zc_guid = if self.blocking { 0 } else { ZEVENT_NONBLOCK };
        let event = match self.dev.kernel.call(ioc, &input, &[], &mut self.dst) {
            Ok(out) => output(ioc, &out, &self.dst).map(|list| EventRecord {
                list,
                dropped: out.zc_cookie,
            }),
            Err(Errno::ENOENT) if !self.blocking => return None,
            Err(Errno::EINTR) => return Some(Err(Error::from_errno(ioc, Errno::EINTR))),
            Err(errno) => Err(Error::from_errno(ioc, errno)),
        };
        self.failed = event.is_err();
        Some(event)
    }
}

impl ZfsDevice {
    /// A stream of the kernel's events from the oldest it keeps (`ZFS_IOC_EVENTS_NEXT`), which does not block until
    /// [`EventStream::set_blocking`] says to.
    ///
    /// # Errors
    ///
    /// [`Error::Open`] when `/dev/zfs` cannot be opened again for the stream. The iterator returns [`Error::Failed`]
    /// with `EPERM` unless the caller has `CAP_SYS_ADMIN` (`zfs_secpolicy_config`, `module/zfs/zfs_ioctl.c`),
    /// and with `ESHUTDOWN` when the module is being unloaded.
    pub fn events(&self) -> Result<EventStream<'_>, Error> {
        Ok(EventStream {
            dev: self,
            stream: self.kernel.reopen()?,
            blocking: false,
            dst: vec![0; FIRST_BUFFER],
            failed: false,
        })
    }
}

#[cfg(test)]
mod tests;
