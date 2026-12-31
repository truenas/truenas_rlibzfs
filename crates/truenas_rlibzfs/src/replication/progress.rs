// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::RawFd;
use std::sync::Mutex;

use truenas_zfs_ioctl::Errno;

use crate::error::Error;
use crate::zfs::Zfs;

/// How far a [`Zfs::send`] has got, for another thread of the process to read with [`SendProgress::status`] while
/// the send runs, as `zfs send -v` and `-V` report it.
///
/// Each send that runs at the same time as another needs one of its own, since a send replaces what the other
/// reported.
#[derive(Debug, Default)]
pub struct SendProgress {
    current: Mutex<Option<Current>>,
}

#[derive(Clone, Debug)]
struct Current {
    snapshot: String,
    from: Option<String>,
    fd: RawFd,
    estimate: Option<u64>,
    index: usize,
    count: usize,
}

/// The stream that a send is writing, as [`SendProgress::status`] reads it.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendStatus {
    /// The snapshot whose stream it is.
    pub snapshot: String,
    /// The stream's incremental source, if it has one.
    pub from_name: Option<String>,
    /// The bytes of the stream written so far.
    pub bytes: u64,
    /// The blocks of the stream read so far.
    pub blocks: u64,
    /// The kernel's estimate of the stream's size (`ZFS_IOC_SEND_SPACE`), made before the stream started.
    pub estimate: Option<u64>,
    /// Which of the send's streams it is, from 0. A recursive send or one with intermediate snapshots writes one
    /// stream for each snapshot.
    pub stream_index: usize,
    /// How many streams the send writes.
    pub stream_count: usize,
}

impl SendProgress {
    /// Progress that no send has started yet.
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn start(
        &self,
        snapshot: &str,
        from: Option<&str>,
        fd: RawFd,
        estimate: Option<u64>,
        index: usize,
        count: usize,
    ) {
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = Some(Current {
            snapshot: snapshot.to_owned(),
            from: from.map(str::to_owned),
            fd,
            estimate,
            index,
            count,
        });
    }

    pub(crate) fn stop(&self) {
        *self.current.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The stream that the send is writing, or `None` before it starts one, between two and once it is done. The
    /// kernel answers only to the process that sends (`ZFS_IOC_SEND_PROGRESS`, `zfs_ioc_send_progress`,
    /// `module/zfs/zfs_ioctl.c`), so `zfs` must be a handle of that process.
    pub fn status(&self, zfs: &Zfs) -> Result<Option<SendStatus>, Error> {
        let current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        let Some(current) = current.as_ref() else {
            return Ok(None);
        };
        match zfs.device().send_progress(&current.snapshot, current.fd) {
            Ok(progress) => Ok(Some(SendStatus {
                snapshot: current.snapshot.clone(),
                from_name: current.from.clone(),
                bytes: progress.bytes,
                blocks: progress.blocks,
                estimate: current.estimate,
                stream_index: current.index,
                stream_count: current.count,
            })),
            Err(e) if e.errno() == Some(Errno::ENOENT) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}
