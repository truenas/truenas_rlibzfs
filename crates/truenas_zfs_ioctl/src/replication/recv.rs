// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::{AsRawFd, BorrowedFd};

use truenas_nvpair::{NvList, NvValue};

use crate::dataset::key::WrappingKey;
use crate::device::ZfsDevice;
use crate::error::{Errno, Error, error_list};
use crate::kernel::call::push_name;
use crate::kernel::ioc::Ioc;

/// The size of a `dmu_replay_record_t` (`include/sys/zfs_ioctl.h`), each record of a send stream, the payloads
/// some records carry aside.
pub const REPLAY_RECORD_LEN: usize = 312;

/// What [`ZfsDevice::receive`] sends.
#[derive(Clone, Copy, Debug)]
pub struct RecvArgs<'a> {
    /// The filesystem whose permissions and pool the kernel checks: the snapshot's own when it exists, and its
    /// parent when the receive creates it, as `lzc_receive` names it (`recv_impl`, `lib/libzfs_core/libzfs_core.c`).
    pub name: &'a str,
    /// The snapshot to create, as `filesystem@snapshot`. A full stream creates the filesystem, which must not exist
    /// unless `force` is set, and an incremental stream needs it.
    pub snapshot: &'a str,
    /// The first record of the stream, as it was read from it, not byteswapped. It is the stream's `DRR_BEGIN`,
    /// or for a resumed stream whichever record comes first.
    pub begin_record: &'a [u8; REPLAY_RECORD_LEN],
    /// The rest of the stream, which the kernel reads up to and including its `DRR_END`.
    pub fd: BorrowedFd<'a>,
    /// Properties to set as received, which replace the ones received before.
    pub props: Option<&'a NvList>,
    /// Properties to set locally, and, as a name with no value, properties to inherit rather than take as
    /// received. A name with no value that the kernel cannot inherit is left alone.
    pub local_props: Option<&'a NvList>,
    /// The origin of a clone, which a stream whose `DRR_BEGIN` has `DRR_FLAG_CLONE` needs.
    pub origin: Option<&'a str>,
    /// Lets an incremental stream discard what the filesystem changed since the stream's start, with the snapshots
    /// after it, and a full stream replace a filesystem that is not encrypted.
    pub force: bool,
    /// Rewrites the blocks of an existing snapshot that are damaged with the blocks of the stream, rather than
    /// creating a snapshot.
    pub heal: bool,
    /// Keeps what was received when the stream breaks off, so that it can be resumed.
    pub resumable: bool,
    /// The wrapping key of an encryption root that the receive creates, from a stream that is not raw and the
    /// encryption properties in `local_props`. The list that carries it is packed straight into `memfd_secret`
    /// memory, as for [`ZfsDevice::load_key`].
    pub key: Option<&'a WrappingKey>,
}

/// What a receive reports, as `zfs_ioc_recv_new` puts it in its output list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecvOutcome {
    /// The bytes of the stream the kernel read.
    pub read_bytes: u64,
    /// The `zprop_errflags_t`: `1` when properties received before could not be cleared, and `2` when the
    /// properties of before could not be restored after a failure.
    pub error_flags: u64,
    /// Each property that could not be set, with its error.
    pub failed_props: Vec<(String, Errno)>,
}

impl ZfsDevice {
    /// Receives a send stream into a snapshot (`ZFS_IOC_RECV_NEW`; `dmu_recv_begin` and `dmu_recv_stream`,
    /// `module/zfs/dmu_recv.c`), returning when the stream's `DRR_END` is read. The kernel sets `props` and
    /// `local_props` before it reads the stream, and a property it cannot set fails no receive.
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `EINVAL` for a snapshot name without `@` or with `%`, a `begin_record` without the
    /// stream's magic number, or a full stream over an encrypted filesystem; `EEXIST` for a filesystem that a full
    /// stream would replace without `force`, or a snapshot that exists; `ENODEV` for an incremental stream whose
    /// start is not a snapshot of the filesystem; `ETXTBSY` for a filesystem changed since that snapshot, without
    /// `force`; `ENOTSUP` for a stream that needs a feature the pool lacks; `ECKSUM` (`EBADE`, `52`) for a stream
    /// whose checksum fails; `EBADF` for a descriptor that is not open; `EINTR` for a signal; and `EPERM` without
    /// the permission.
    /// [`Error::SecretMemory`] when a key is given and no `memfd_secret` memory can be had.
    pub fn receive(&self, args: &RecvArgs<'_>) -> Result<RecvOutcome, Error> {
        let ioc = Ioc::RecvNew;
        let mut list = NvList::new();
        push_name(&mut list, "snapname", args.snapshot)?;
        for (key, props) in [("props", args.props), ("localprops", args.local_props)] {
            if let Some(props) = props {
                list.push(key, NvValue::Nvlist(props.clone())).expect("a short name");
            }
        }
        if let Some(origin) = args.origin {
            push_name(&mut list, "origin", origin)?;
        }
        list.push("begin_record", NvValue::ByteArray(args.begin_record.to_vec()))
            .expect("a short name");
        list.push("input_fd", args.fd.as_raw_fd()).expect("a short name");
        for (key, set) in [
            ("force", args.force),
            ("heal", args.heal),
            ("resumable", args.resumable),
        ] {
            if set {
                list.push(key, NvValue::Boolean).expect("a short name");
            }
        }
        let out = self.new_style_keyed(ioc, args.name, list, args.key)?;
        let bad = |what| Error::BadReply { ioc, what };
        let errors: &NvList = out.lookup("errors").map_err(|_| bad("no list of errors"))?;
        Ok(RecvOutcome {
            read_bytes: out.lookup("read_bytes").map_err(|_| bad("no read_bytes"))?,
            error_flags: out.lookup("error_flags").map_err(|_| bad("no error_flags"))?,
            failed_props: error_list(ioc, errors)?.0,
        })
    }
}

#[cfg(test)]
mod tests;
