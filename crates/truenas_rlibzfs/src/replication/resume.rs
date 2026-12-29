// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::BorrowedFd;

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{ResumePoint, SendFlags, SendSpaceArgs};

use super::error::{ReplicationError, TokenError};
use super::inflate::inflate;
use super::progress::SendProgress;
use super::recv::replication;
use super::send::with_output;
use super::stream::Fletcher4;
use crate::error::Error;
use crate::props::ZfsTypes;
use crate::resource::name::name_error;
use crate::zfs::Zfs;

/// The version of the tokens the kernel writes (`ZFS_SEND_RESUME_TOKEN_VERSION`).
const TOKEN_VERSION: u32 = 1;

/// The kernel's lists take a few hundred bytes.
const MAX_TOKEN_LIST: u64 = 1 << 20;

/// What a `receive_resume_token` holds: the stream that a resumable receive was receiving when it broke off, and how
/// far it got, as `zfs send -nvt` prints it (`get_receive_resume_token_impl`, `module/zfs/dsl_dataset.c`).
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResumeToken {
    /// The snapshot sent, by its name where it was sent from (`toname`).
    pub to_name: String,
    /// The GUID of the snapshot sent (`toguid`).
    pub to_guid: u64,
    /// The GUID of the incremental source of an incremental stream (`fromguid`).
    pub from_guid: Option<u64>,
    /// The object the receive got to (`object`).
    pub object: u64,
    /// The offset in the object that the receive got to (`offset`).
    pub offset: u64,
    /// The bytes of the stream received (`bytes`).
    pub bytes: u64,
    /// Whether the stream carried blocks larger than 128 KiB as they are (`largeblockok`).
    pub large_blocks: bool,
    /// Whether the stream carried embedded data (`embedok`).
    pub embed_data: bool,
    /// Whether the stream carried blocks as they are compressed (`compressok`).
    pub compressed: bool,
    /// Whether the stream was raw (`rawok`).
    pub raw: bool,
    /// Whether the stream sent a saved partial receive (`savedok`), which only `zfs send -S` adds.
    pub saved: bool,
    /// The GUIDs of the snapshots that a redacted stream was redacted with (`redact_snaps`).
    pub redact_snaps: Option<Vec<u64>>,
    /// The GUIDs of the snapshots that the redaction bookmark that a redacted stream started from was redacted with
    /// (`book_redact_snaps`).
    pub book_redact_snaps: Option<Vec<u64>>,
}

fn hex_number(text: &str) -> Option<u64> {
    let valid = text.len() <= 16 && text.bytes().all(|b| b.is_ascii_hexdigit());
    valid.then(|| u64::from_str_radix(text, 16).ok()).flatten()
}

fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    let (pairs, []) = text.as_bytes().as_chunks::<2>() else {
        return None;
    };
    let digit = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
    pairs
        .iter()
        .map(|&[high, low]| Some(digit(high)? << 4 | digit(low)?))
        .collect()
}

fn number(list: &NvList, name: &'static str) -> Result<u64, TokenError> {
    match list.get(name) {
        Some(NvValue::Uint64(n)) => Ok(*n),
        _ => Err(TokenError::Missing(name)),
    }
}

fn guids(list: &NvList, name: &str) -> Option<Vec<u64>> {
    match list.get(name) {
        Some(NvValue::Uint64Array(guids)) => Some(guids.clone()),
        _ => None,
    }
}

impl ResumeToken {
    /// Decodes a token as `zfs send -t` does (`zfs_send_resume_token_to_nvlist`, `lib/libzfs/libzfs_sendrecv.c`):
    /// `<version>-<checksum>-<length>-<payload>`, where the payload is the hex of a zlib stream of a packed list of
    /// `<length>` bytes, and the checksum the first word of the payload's fletcher-4.
    ///
    /// # Errors
    ///
    /// The [`TokenError`] that names what is wrong with it. The payload must be an even number of hex digits, which
    /// libzfs does not check, and the list may take at most 1 MiB.
    pub fn decode(token: &str) -> Result<Self, TokenError> {
        let mut parts = token.splitn(4, '-');
        let (Some(version), Some(checksum), Some(length), Some(payload)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(TokenError::Format);
        };
        let decimal = version.bytes().all(|b| b.is_ascii_digit());
        let version: u32 = decimal
            .then(|| version.parse().ok())
            .flatten()
            .ok_or(TokenError::Format)?;
        let (Some(checksum), Some(length)) = (hex_number(checksum), hex_number(length)) else {
            return Err(TokenError::Format);
        };
        if version != TOKEN_VERSION {
            return Err(TokenError::Version(version));
        }
        let compressed = hex_bytes(payload).ok_or(TokenError::NotHex)?;
        if Fletcher4::of(&compressed).0[0] != checksum {
            return Err(TokenError::Checksum);
        }
        if length > MAX_TOKEN_LIST {
            return Err(TokenError::Decompression);
        }
        let packed = inflate(&compressed, length as usize).map_err(|_| TokenError::Decompression)?;
        if packed.len() as u64 != length {
            return Err(TokenError::Decompression);
        }
        let list = NvList::unpack(&packed).map_err(|_| TokenError::Unpack)?;
        let to_name = match list.get("toname") {
            Some(NvValue::String(name)) => name.to_str().map_err(|_| TokenError::Missing("toname"))?.to_owned(),
            _ => return Err(TokenError::Missing("toname")),
        };
        Ok(Self {
            to_name,
            object: number(&list, "object")?,
            offset: number(&list, "offset")?,
            bytes: number(&list, "bytes")?,
            to_guid: number(&list, "toguid")?,
            from_guid: number(&list, "fromguid").ok().filter(|&guid| guid != 0),
            large_blocks: list.contains("largeblockok"),
            embed_data: list.contains("embedok"),
            compressed: list.contains("compressok"),
            raw: list.contains("rawok"),
            saved: list.contains("savedok"),
            redact_snaps: guids(&list, "redact_snaps"),
            book_redact_snaps: guids(&list, "book_redact_snaps"),
        })
    }
}

/// A resumed stream in the terms of `zfs send -t`: the token of the receive that broke off, and what the stream
/// carries besides what the token says it carried. Its default adds nothing, with the token still to be given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResumeStream<'a> {
    /// The `receive_resume_token` of the receive to resume, as `zfs send -t` takes it.
    pub token: &'a str,
    /// Blocks larger than 128 KiB as they are (`-L`).
    pub large_blocks: bool,
    /// Embedded data as embedded records (`-e`).
    pub embed_data: bool,
    /// Blocks as they are compressed (`-c`).
    pub compressed: bool,
    /// A raw stream (`-w`), which implies the three above.
    pub raw: bool,
}

impl ResumeStream<'_> {
    fn flags(&self, token: &ResumeToken) -> SendFlags {
        let mut flags = SendFlags::empty();
        flags.set(
            SendFlags::LARGE_BLOCK,
            self.large_blocks || self.raw || token.large_blocks,
        );
        flags.set(SendFlags::EMBED_DATA, self.embed_data || self.raw || token.embed_data);
        flags.set(SendFlags::COMPRESS, self.compressed || self.raw || token.compressed);
        flags.set(SendFlags::RAW, self.raw || token.raw);
        flags.set(SendFlags::SAVED, token.saved);
        flags
    }
}

/// What [`Zfs::resume_send`] resumes, and where it writes.
#[derive(Clone, Copy, Debug)]
pub struct ResumeSendArgs<'a> {
    /// The stream.
    pub stream: ResumeStream<'a>,
    /// Where the stream goes, as for [`SendArgs::output`](crate::SendArgs::output).
    pub output: BorrowedFd<'a>,
    /// Where another thread can read how far the send has got. The estimate of a resumed stream walks what is left
    /// of the snapshot.
    pub progress: Option<&'a SendProgress>,
}

impl Zfs {
    /// Writes the rest of the stream that a resumable receive broke off from, as `zfs send -t` writes it
    /// (`zfs_send_resume_impl_cb_impl`, `lib/libzfs/libzfs_sendrecv.c`), byte for byte: the snapshot is the one
    /// nearest the token's name with the token's GUID, and an incremental stream's source the snapshot, or else
    /// the bookmark, nearest the token's name with its GUID, as `guid_to_name` finds them. The stream starts where
    /// the token says, with what the token says it carried, and the call returns once all of it is written.
    ///
    /// # Errors
    ///
    /// [`Error::Replication`] with [`ReplicationError::BadResumeToken`] for a token that cannot be decoded,
    /// [`ReplicationError::RedactedResume`] for one of a redacted stream,
    /// [`ReplicationError::ResumeSnapshotGone`] when no snapshot has the token's GUID and none its name, and
    /// [`ReplicationError::ResumeSnapshotChanged`] when only one has its name, and
    /// [`ReplicationError::ResumeSourceGone`] when no snapshot or bookmark has the incremental source's GUID. For
    /// the send itself, the errors of [`Zfs::send`].
    pub fn resume_send(&self, args: &ResumeSendArgs<'_>) -> Result<(), Error> {
        let token = ResumeToken::decode(args.stream.token)
            .map_err(|e| replication(args.stream.token, ReplicationError::BadResumeToken(e)))?;
        let to_name = token.to_name.as_str();
        if token.redact_snaps.is_some() || token.book_redact_snaps.is_some() {
            return Err(replication(to_name, ReplicationError::RedactedResume));
        }
        let Some(snapshot) = self.guid_to_name(to_name, token.to_guid)? else {
            let types = ZfsTypes::FILESYSTEM | ZfsTypes::VOLUME | ZfsTypes::SNAPSHOT;
            let reason = match name_error(to_name, types, false).is_none() && self.kind_if_any(to_name)?.is_some() {
                true => ReplicationError::ResumeSnapshotChanged(to_name.to_owned()),
                false => ReplicationError::ResumeSnapshotGone(to_name.to_owned()),
            };
            return Err(replication(to_name, reason));
        };
        let from = match token.from_guid {
            Some(guid) => match self.guid_to_name_or_bookmark(to_name, guid)? {
                Some(from) => Some(from),
                None => return Err(replication(to_name, ReplicationError::ResumeSourceGone(guid))),
            },
            None => None,
        };
        let flags = args.stream.flags(&token);
        let resume = Some(ResumePoint {
            object: token.object,
            offset: token.offset,
        });
        with_output(&snapshot, args.output, |out| {
            let send = truenas_zfs_ioctl::SendArgs {
                snapshot: &snapshot,
                from: from.as_deref(),
                fd: out.as_fd(),
                flags,
                resume,
                redaction_bookmark: None,
            };
            let space = SendSpaceArgs {
                snapshot: &snapshot,
                from: from.as_deref(),
                flags: flags - SendFlags::SAVED,
                resume,
                resumed_bytes: Some(token.bytes),
                ..Default::default()
            };
            self.send_watched(&send, &space, args.progress.map(|progress| (progress, 0, 1)))
                .map_err(|e| self.send_failure(e, &snapshot, from.as_deref()))
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
