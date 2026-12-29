// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::{AsRawFd, BorrowedFd, RawFd};

use bitflags::bitflags;
use truenas_nvpair::{NvList, NvValue};

use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::push_name;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

bitflags! {
    /// What a send stream may hold beyond the plainest records, as `lzc_send_flags` names it
    /// (`include/libzfs_core.h`).
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct SendFlags: u32 {
        /// `embedok`: blocks whose data is embedded in their block pointer go as `DRR_WRITE_EMBEDDED` records,
        /// which a receiving pool can take only with the `embedded_data` feature.
        const EMBED_DATA = 1 << 0;
        /// `largeblockok`: blocks larger than 128 KiB go whole rather than split.
        const LARGE_BLOCK = 1 << 1;
        /// `compressok`: blocks go compressed as they are on disk.
        const COMPRESS = 1 << 2;
        /// `rawok`: blocks go as they are on disk, an encrypted one still encrypted, so that no key needs to be
        /// loaded.
        const RAW = 1 << 3;
        /// `savedok`: what a resumable receive that was interrupted saved goes, rather than a snapshot.
        const SAVED = 1 << 4;
    }
}

/// Where a send stream that broke off starts again, as its resume token gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResumePoint {
    /// The object.
    pub object: u64,
    /// The offset within it.
    pub offset: u64,
}

/// What [`ZfsDevice::send`] sends.
#[derive(Clone, Copy, Debug)]
pub struct SendArgs<'a> {
    /// The snapshot to send, or with [`SendFlags::SAVED`] the filesystem whose saved receive goes.
    pub snapshot: &'a str,
    /// The earlier snapshot or bookmark of an incremental stream, by its full name. `None` sends a full stream.
    pub from: Option<&'a str>,
    /// Where the kernel writes the stream.
    pub fd: BorrowedFd<'a>,
    /// What the stream may hold.
    pub flags: SendFlags,
    /// Where a resumed stream starts.
    pub resume: Option<ResumePoint>,
    /// The redaction bookmark whose list leaves blocks out of a redacted stream.
    pub redaction_bookmark: Option<&'a str>,
}

/// What [`ZfsDevice::send_space`] estimates.
#[derive(Clone, Copy, Debug, Default)]
pub struct SendSpaceArgs<'a> {
    /// The snapshot, as for [`SendArgs::snapshot`].
    pub snapshot: &'a str,
    /// The start of an incremental stream, as for [`SendArgs::from`].
    pub from: Option<&'a str>,
    /// What the stream may hold. The kernel takes no [`SendFlags::SAVED`] for an estimate.
    pub flags: SendFlags,
    /// Where a resumed stream starts.
    pub resume: Option<ResumePoint>,
    /// The bytes a resumed stream sent before it broke off, which the kernel takes off an estimate it makes from
    /// space accounting.
    pub resumed_bytes: Option<u64>,
    /// The redaction bookmark, as for [`SendArgs::redaction_bookmark`].
    pub redaction_bookmark: Option<&'a str>,
    /// A descriptor that names the estimate to [`ZfsDevice::send_progress`] while the kernel walks the
    /// snapshot for it.
    pub fd: Option<BorrowedFd<'a>>,
}

/// How far a send has got, as [`ZfsDevice::send_progress`] reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SendProgress {
    /// The bytes of the stream written so far.
    pub bytes: u64,
    /// The blocks the kernel has visited.
    pub blocks: u64,
}

fn push_flags(list: &mut NvList, flags: SendFlags) {
    for (flag, name) in [
        (SendFlags::LARGE_BLOCK, "largeblockok"),
        (SendFlags::EMBED_DATA, "embedok"),
        (SendFlags::COMPRESS, "compressok"),
        (SendFlags::RAW, "rawok"),
        (SendFlags::SAVED, "savedok"),
    ] {
        if flags.contains(flag) {
            list.push(name, NvValue::Boolean).expect("a short name");
        }
    }
}

fn push_resume(list: &mut NvList, resume: Option<ResumePoint>) {
    if let Some(ResumePoint { object, offset }) = resume {
        list.push("resume_object", object).expect("a short name");
        list.push("resume_offset", offset).expect("a short name");
    }
}

impl ZfsDevice {
    /// Writes the send stream of a snapshot to a descriptor (`ZFS_IOC_SEND_NEW`; `dmu_send`,
    /// `module/zfs/dmu_send.c`), returning when all of it is written. The stream is one snapshot's records from its
    /// `DRR_BEGIN` to its `DRR_END`. The kernel writes it only to a descriptor whose file it can write from inside the
    /// kernel, which since Linux 5.10 leaves out `/dev/null` and other character devices, but not pipes
    /// (`lzc_send_wrapper`, `lib/libzfs_core/libzfs_core.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` for a snapshot or `from` that does not exist, `EXDEV` for a `from` that is not
    /// an earlier snapshot of the same filesystem or its origins, `EACCES` for an encrypted snapshot whose key is
    /// not loaded and no [`SendFlags::RAW`], `EBADF` for a descriptor that is not open, `EINVAL` for one the kernel
    /// cannot write, `EPIPE` when the reader goes away, `EINTR` for a signal, and `EPERM` without the permission.
    pub fn send(&self, args: &SendArgs<'_>) -> Result<(), Error> {
        let mut list = NvList::new();
        list.push("fd", args.fd.as_raw_fd()).expect("a short name");
        if let Some(name) = args.from {
            push_name(&mut list, "fromsnap", name)?;
        }
        push_flags(&mut list, args.flags);
        push_resume(&mut list, args.resume);
        if let Some(name) = args.redaction_bookmark {
            push_name(&mut list, "redactbook", name)?;
        }
        self.kernel.new_style(Ioc::SendNew, args.snapshot, &list).map(drop)
    }

    /// Estimates the bytes of a send stream (`ZFS_IOC_SEND_SPACE`). The kernel works it out from space accounting
    /// for a full stream and for one from an earlier snapshot of the same filesystem, and otherwise walks the
    /// snapshot as a send would, without writing anything.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` for a snapshot or `from` that does not exist, `EINVAL` for a `from` that is
    /// neither a snapshot nor a bookmark, and `EXDEV` for one that is not earlier. [`Error::BadArgs`] for
    /// [`SendFlags::SAVED`].
    pub fn send_space(&self, args: &SendSpaceArgs<'_>) -> Result<u64, Error> {
        let ioc = Ioc::SendSpace;
        let mut list = NvList::new();
        if let Some(name) = args.from {
            push_name(&mut list, "from", name)?;
        }
        push_flags(&mut list, args.flags);
        push_resume(&mut list, args.resume);
        if let Some(bytes) = args.resumed_bytes {
            list.push("bytes", bytes).expect("a short name");
        }
        if let Some(name) = args.redaction_bookmark {
            push_name(&mut list, "redactbook", name)?;
        }
        if let Some(fd) = args.fd {
            list.push("fd", fd.as_raw_fd()).expect("a short name");
        }
        let out = self.kernel.new_style(ioc, args.snapshot, &list)?;
        out.lookup::<u64>("space")
            .map_err(|_| Error::BadReply { ioc, what: "no space" })
    }

    /// Reads how far a send of `snapshot` to the descriptor numbered `fd` under way in this process has got
    /// (`ZFS_IOC_SEND_PROGRESS`). The kernel finds the send by the snapshot, the number the send was given and the
    /// process that started it, so that another process, or this one through another number for the same file,
    /// finds nothing. It only compares the number, so another thread can ask while the send owns the descriptor.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no such send is under way, and when the snapshot does not exist.
    /// [`Error::Failed`] with `EBADF` for a negative number, which no send has, without an ioctl.
    pub fn send_progress(&self, snapshot: &str, fd: RawFd) -> Result<SendProgress, Error> {
        let ioc = Ioc::SendProgress;
        let mut input = ZfsCmd::named(snapshot)?;
        input.zc_cookie = u64::try_from(fd).map_err(|_| Error::Failed {
            ioc,
            errno: crate::Errno::EBADF,
        })?;
        let out = self.legacy(ioc, &input, &[])?;
        Ok(SendProgress {
            bytes: out.zc_cookie,
            blocks: out.zc_objset_type,
        })
    }
}

#[cfg(test)]
mod tests;
