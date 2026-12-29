// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;

use truenas_nvpair::NvList;

use crate::device::ZfsDevice;
use crate::error::{Errno, Error};
use crate::kernel::call::push_name;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

const FIRST_BUFFER: usize = 128 * 1024;
const LENGTH: usize = size_of::<u64>();
const MAX_RECORD: u64 = 1 << 30;

/// The records of a pool's history, oldest first, each the list the kernel logged, from [`ZfsDevice::pool_history`].
///
/// It reads the history a buffer at a time as `zpool_get_history` does (`lib/libzfs/libzfs_pool.c`): a record that
/// a buffer cuts off is read again from its start by the next read, and a buffer too small for one record grows to
/// fit it. It ends after the first error.
pub struct HistoryReader<'a> {
    dev: &'a ZfsDevice,
    input: Box<ZfsCmd>,
    buf: Vec<u8>,
    filled: usize,
    pos: usize,
    done: bool,
}

impl fmt::Debug for HistoryReader<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryReader")
            .field("offset", &self.offset())
            .finish_non_exhaustive()
    }
}

impl HistoryReader<'_> {
    /// The offset in the history of the first record not yet returned, from which a later read can go on with
    /// [`PoolHistoryArgs::offset`].
    pub fn offset(&self) -> u64 {
        self.input.zc_history_offset - (self.filled - self.pos) as u64
    }

    fn record(&mut self) -> Option<Result<NvList, Error>> {
        let rest = &self.buf[self.pos..self.filled];
        if rest.len() <= LENGTH {
            return None;
        }
        let len = u64::from_le_bytes(rest[..LENGTH].try_into().expect("eight bytes"));
        if len > (rest.len() - LENGTH) as u64 {
            return None;
        }
        let end = LENGTH + len as usize;
        let record = NvList::unpack(&rest[LENGTH..end]).map_err(|source| Error::Decode {
            ioc: Ioc::PoolGetHistory,
            source,
        });
        self.pos += end;
        Some(record)
    }

    fn read(&mut self) -> Result<bool, Error> {
        let ioc = Ioc::PoolGetHistory;
        let rest = &self.buf[self.pos..self.filled];
        if self.pos == 0 && self.filled > 0 {
            if self.filled < self.buf.len() {
                return Err(Error::BadReply {
                    ioc,
                    what: "a history that ends inside a record",
                });
            }
            let len = u64::from_le_bytes(rest[..LENGTH].try_into().expect("eight bytes"));
            if len > MAX_RECORD {
                return Err(Error::BadReply {
                    ioc,
                    what: "a record longer than a history can be",
                });
            }
            let size = (LENGTH as u64 + len).max(self.buf.len() as u64 * 2) as usize;
            self.buf
                .try_reserve_exact(size - self.buf.len())
                .map_err(|_| Error::from_errno(ioc, Errno::ENOMEM))?;
            self.buf.resize(size, 0);
        }
        self.input.zc_history_offset = self.offset();
        self.filled = 0;
        self.pos = 0;
        let out = self.dev.kernel.legacy(ioc, &self.input, &[], &mut self.buf)?;
        let filled = usize::try_from(out.zc_history_len)
            .ok()
            .filter(|&n| n <= self.buf.len())
            .ok_or(Error::BadReply {
                ioc,
                what: "more history than its buffer holds",
            })?;
        self.input.zc_history_offset = out.zc_history_offset;
        self.filled = filled;
        self.pos = 0;
        Ok(filled > 0)
    }
}

impl Iterator for HistoryReader<'_> {
    type Item = Result<NvList, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        while !self.done {
            if let Some(record) = self.record() {
                self.done = record.is_err();
                return Some(record);
            }
            match self.read() {
                Ok(true) => {}
                Ok(false) => self.done = true,
                Err(e) => {
                    self.done = true;
                    return Some(Err(e));
                }
            }
        }
        None
    }
}

/// What [`ZfsDevice::pool_history`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolHistoryArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// Where in the history to start: 0, or an offset [`HistoryReader::offset`] returned. A pool keeps only the
    /// latest records past those of its creation, so the first record may come after it.
    pub offset: u64,
}

impl ZfsDevice {
    /// The records of a pool's history, oldest first (`ZFS_IOC_POOL_GET_HISTORY`). The first read waits for the
    /// pool's open transaction groups to sync, so that it sees the records they log.
    ///
    /// # Errors
    ///
    /// [`Error::BadName`] here when the name does not fit the kernel's name buffer. The iterator returns
    /// [`Error::Failed`] with `EPERM` unless the caller has `CAP_SYS_ADMIN` (`zfs_secpolicy_config`,
    /// `module/zfs/zfs_ioctl.c`), with `ENOENT` when no pool has the name, and with `ENOTSUP` from a pool older than
    /// version 4.
    pub fn pool_history(&self, args: &PoolHistoryArgs<'_>) -> Result<HistoryReader<'_>, Error> {
        let mut input = ZfsCmd::named(args.pool)?;
        input.zc_history_offset = args.offset;
        Ok(HistoryReader {
            dev: self,
            input,
            buf: vec![0; FIRST_BUFFER],
            filled: 0,
            pos: 0,
            done: false,
        })
    }
}

/// Entry points for the targets in `fuzz/`.
#[cfg(feature = "__fuzz")]
pub mod fuzz {
    use truenas_nvpair::NvList;

    use super::PoolHistoryArgs;
    use crate::error::Error;

    /// Reads at most `limit` records of `log` from a kernel that ends each read at the end of the log or at the
    /// first offset in `stops` past its start, as `spa_history_get` ends one at the end of the pool's creation.
    pub fn read(log: Vec<u8>, stops: Vec<u64>, limit: usize) -> Vec<Result<NvList, Error>> {
        let dev = crate::testing::fake(move |_, cmd, _, dst| {
            let start = cmd.zc_history_offset.min(log.len() as u64);
            let stop = stops.iter().copied().filter(|&s| s > start).min().unwrap_or(u64::MAX);
            let end = stop.min(log.len() as u64).min(start + dst.len() as u64);
            let (start, end) = (start as usize, end as usize);
            dst[..end - start].copy_from_slice(&log[start..end]);
            cmd.zc_history_len = (end - start) as u64;
            cmd.zc_history_offset = end as u64;
            Ok(())
        });
        match dev.pool_history(&PoolHistoryArgs {
            pool: "fuzz",
            offset: 0,
        }) {
            Ok(history) => history.take(limit).collect(),
            Err(e) => vec![Err(e)],
        }
    }
}

impl ZfsDevice {
    /// Logs `message` to the history of the pool of this thread's last successful ioctl that the kernel lets log,
    /// which is one that changes a dataset or pool, once (`ZFS_IOC_LOG_HISTORY`; `zfs_ioc_log_history`,
    /// `module/zfs/zfs_ioctl.c`). The kernel forgets the pool when it logs, so another message needs another such
    /// ioctl first.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EPERM` when no such ioctl came before it on this thread, and `ENOTSUP` for a pool too
    /// old to keep a history.
    pub fn log_history(&self, message: &str) -> Result<(), Error> {
        let ioc = Ioc::LogHistory;
        let mut list = NvList::new();
        push_name(&mut list, "message", message)?;
        self.kernel.new_style(ioc, "", &list).map(drop)
    }
}

#[cfg(test)]
mod tests;
