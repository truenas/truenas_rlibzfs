// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::{fmt, io};

use truenas_zfs_ioctl::Errno;

/// What is wrong with a stream that a receive reads, in the words of `zfs receive`
/// (`lib/libzfs/libzfs_sendrecv.c`).
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamError {
    /// The stream ended before a record or payload it announced ("failed to read from stream").
    Truncated,
    /// The first record is not the begin record of a ZFS stream ("invalid stream (bad magic number)").
    BadMagic,
    /// The stream is deduplicated, which ZFS no longer receives and `zstream redup` undoes.
    Deduplicated,
    /// The stream needs the features of these bits, which ZFS does not know ("stream has unsupported feature").
    UnsupportedFeatures(u64),
    /// The begin record names a kind of stream other than a single or a compound one.
    BadHeaderType(u64),
    /// The begin record's snapshot name has no NUL or no `@`, or is not UTF-8 ("invalid stream (bad snapshot
    /// name)").
    BadSnapshotName,
    /// The header of a compound stream is not followed by an end record.
    NoHeaderEnd,
    /// The checksum after the header of a compound stream does not match it ("incorrect header checksum").
    HeaderChecksum,
    /// The header of a compound stream is longer than libzfs reads, which is 64 MiB ("nvlist too large").
    HeaderTooLarge(u32),
    /// The header of a compound stream cannot be read, or lacks or mistypes what it names ("invalid stream
    /// (malformed nvlist)").
    BadHeader(&'static str),
    /// A record has a type that ZFS does not know ("invalid record type").
    BadRecordType(u32),
    /// The stream begins with the end record that closes a compound stream, so it holds nothing to receive.
    NothingToReceive,
    /// A compound stream holds another compound stream.
    NestedCompound,
    /// A begin record names an objset type that is neither a filesystem's nor a volume's ("invalid record type").
    BadObjsetType(u32),
    /// A stream inside a compound stream is of a snapshot outside the filesystem or volume the compound stream sent.
    OutsideSent(String),
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the stream ends early"),
            Self::BadMagic => f.write_str("the stream does not begin with a ZFS begin record"),
            Self::Deduplicated => f.write_str("the stream is deduplicated; zstream redup undoes that"),
            Self::UnsupportedFeatures(bits) => write!(f, "the stream needs unknown features {bits:#x}"),
            Self::BadHeaderType(kind) => write!(f, "the stream has the unknown header type {kind}"),
            Self::BadSnapshotName => f.write_str("the begin record names no snapshot"),
            Self::NoHeaderEnd => f.write_str("the header of the compound stream has no end record"),
            Self::HeaderChecksum => f.write_str("the header of the compound stream fails its checksum"),
            Self::HeaderTooLarge(len) => write!(f, "the header of the compound stream is too large ({len} bytes)"),
            Self::BadHeader(what) => write!(f, "the header of the compound stream is malformed: {what}"),
            Self::BadRecordType(kind) => write!(f, "the stream has a record of the unknown type {kind}"),
            Self::NothingToReceive => f.write_str("the stream begins with an end record"),
            Self::NestedCompound => f.write_str("the compound stream holds another compound stream"),
            Self::BadObjsetType(kind) => write!(f, "the begin record names the unknown objset type {kind}"),
            Self::OutsideSent(snapshot) => {
                write!(f, "the compound stream holds {snapshot:?}, outside what it sent")
            }
        }
    }
}

/// What is wrong with a resume token, in the words of `zfs send -t` after "resume token is corrupt"
/// (`zfs_send_resume_token_to_nvlist`, `lib/libzfs/libzfs_sendrecv.c`).
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenError {
    /// It is not a decimal version, a hex checksum and a hex length, each followed by `-`, then the payload
    /// ("invalid format").
    Format,
    /// Its version is not 1, the one ZFS writes ("invalid version").
    Version(u32),
    /// The payload is not an even number of hex digits ("payload is not hex-encoded").
    NotHex,
    /// The payload's fletcher-4 does not start with the checksum ("incorrect checksum").
    Checksum,
    /// The payload is not a zlib stream of as many bytes as the length, or the length is more than 1 MiB
    /// ("decompression failed").
    Decompression,
    /// The bytes the payload holds are not a packed list ("nvlist_unpack failed").
    Unpack,
    /// The list lacks the named field, or holds it as another type.
    Missing(&'static str),
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format => f.write_str("resume token is corrupt (invalid format)"),
            Self::Version(version) => write!(f, "resume token is corrupt (invalid version {version})"),
            Self::NotHex => f.write_str("resume token is corrupt (payload is not hex-encoded)"),
            Self::Checksum => f.write_str("resume token is corrupt (incorrect checksum)"),
            Self::Decompression => f.write_str("resume token is corrupt (decompression failed)"),
            Self::Unpack => f.write_str("resume token is corrupt (nvlist_unpack failed)"),
            Self::Missing(field) => write!(f, "resume token is corrupt (no {field})"),
        }
    }
}

impl std::error::Error for TokenError {}

/// Why a send or receive failed, in the cases that replication tools tell apart. Each names the words of `zfs send`
/// or `zfs receive` for it (`lib/libzfs/libzfs_sendrecv.c`).
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Debug)]
pub enum ReplicationError {
    /// Reading or writing the stream failed, as when the other end of a pipe closed (`EPIPE`, "Broken pipe").
    Io(io::Error),
    /// The stream cannot be received.
    BadStream(StreamError),
    /// The named incremental source is not an earlier snapshot of the same filesystem or volume, or of one it was
    /// cloned from ("not an earlier snapshot from the same fs").
    NotEarlier(String),
    /// The named incremental source does not exist ("incremental source (%s) does not exist").
    NoIncrementalSource(String),
    /// A recursive send needs the named snapshot, of a filesystem or volume beneath the one sent that was created
    /// before the snapshot sent, and it does not exist ("snapshot %s does not exist").
    MissingSnapshot(String),
    /// The named filesystem or volume is encrypted, and the stream carries properties, which takes a raw stream
    /// ("encrypted dataset %s may not be sent with properties without the raw flag").
    NeedsRaw(String),
    /// The key of the named filesystem or volume is not loaded, and the stream is not raw ("dataset key must be
    /// loaded", and for a receive "inherited key must be loaded").
    KeyNotLoaded(String),
    /// The snapshot has microzaps larger than 128 KiB, which only a stream with large blocks or a raw one carries
    /// ("source snapshot contains large microzaps").
    NeedsLargeBlocks,
    /// The list of snapshots and properties in a compound stream's header has the given size, which is more than
    /// libzfs receives ("the size of the list of snapshots and properties is too large to be received").
    HeaderTooLarge(usize),
    /// A signal interrupted the kernel ("signal received").
    Interrupted,
    /// The replication was cancelled before its stream was all moved, with
    /// [`ReplicationCancel::cancel`](crate::ReplicationCancel::cancel).
    Cancelled,
    /// A send of intermediate snapshots names no incremental source.
    IntermediatesNeedFrom,
    /// A replication cannot put the named filesystems and volumes in an order to send them, since each waits for
    /// another of them. A clone waits for the filesystem or volume of its origin. Each one also waits for the one above
    /// it. So a clone of a snapshot beneath itself waits for itself. A promote of a clone made beneath its origin makes
    /// one.
    DependencyCycle(Vec<String>),
    /// A send of more than one snapshot names the given bookmark as its incremental source ("multiple snapshots
    /// cannot be sent from a bookmark").
    BookmarkWithMany(String),
    /// A send of more than one snapshot names an incremental source of another filesystem or volume than its
    /// origin ("incremental source must be in same filesystem").
    NotSameFilesystem(String),
    /// A receive of a stream of more than one filesystem or snapshot names a snapshot to receive into ("cannot
    /// specify snapshot name for multi-snapshot stream").
    SnapshotForMany,
    /// A receive names an origin for a compound stream, which `zfs receive` would ignore. Only the stream of one
    /// snapshot without its properties is received as a clone.
    OriginForCompound,
    /// The named origin of a clone to receive does not exist ("specified origin fs does not exist").
    NoOrigin(String),
    /// No snapshot has the GUID of the origin of the named clone that the stream sent ("local origin for clone does
    /// not exist").
    NoCloneOrigin(String),
    /// The named filesystem or volume exists, and a full stream would replace it, which takes a forced receive
    /// ("destination exists, must specify -F to overwrite it").
    NeedsForce(String),
    /// A full stream would replace a filesystem or volume that has snapshots, the named one among them
    /// ("destination has snapshots, must destroy them to overwrite it").
    HasSnapshots(String),
    /// A stream of a volume would replace the named root filesystem of a pool ("cannot overwrite with a ZVOL").
    VolumeOverRoot(String),
    /// A stream of a volume would replace a filesystem with children, the named one among them ("destination has
    /// children, cannot overwrite with a ZVOL").
    VolumeOverChildren(String),
    /// A stream would resume a receive into the named filesystem or volume, which existed before the receive it
    /// resumes, without force ("Resuming recv on existing destination must specify -F to overwrite it").
    ResumeExists(String),
    /// A full stream would replace the named clone ("destination is a clone, must destroy it to overwrite it").
    IsClone(String),
    /// A raw stream would add to the named filesystem or volume, which is not encrypted ("cannot perform raw
    /// receive on top of existing unencrypted dataset").
    RawOverUnencrypted(String),
    /// A forced receive would replace the named filesystem or volume, which is encrypted or which an encrypted
    /// stream would replace ("zfs receive -F cannot be used to destroy an encrypted filesystem or overwrite an
    /// unencrypted one with an encrypted one").
    ForceOverEncrypted(String),
    /// The named filesystem or volume does not exist, and the stream adds to it ("destination does not exist").
    NoDestination(String),
    /// The named parent of a filesystem or volume to receive does not exist.
    NoParent(String),
    /// The named parent of a filesystem or volume to receive is not a filesystem ("parent is not a filesystem").
    ParentNotFilesystem(String),
    /// The most recent snapshot of the named filesystem or volume is not the stream's incremental source ("most
    /// recent snapshot does not match incremental source").
    SourceMismatch(String),
    /// The named filesystem or volume changed since its most recent snapshot, which only a forced receive discards
    /// ("destination has been modified since most recent snapshot").
    Modified(String),
    /// The named snapshot exists, or for a new filesystem or volume its name is taken ("destination already
    /// exists").
    Exists(String),
    /// A raw stream's encryption key could not be made for the named filesystem or volume ("failed to create
    /// encryption key").
    NewKeyFailed(String),
    /// A raw stream's encryption key is not that of the named filesystem or volume it adds to ("encryption key
    /// does not match existing key").
    KeyMismatch(String),
    /// A stream that is not raw carries data embedded in block pointers, which the named filesystem or volume cannot
    /// take because it is encrypted or would be once received ("incompatible embedded data stream feature with
    /// encrypted receive"). A refusal of such a stream into a target that is not encrypted is [`Error::Ioctl`].
    ///
    /// [`Error::Ioctl`]: crate::Error::Ioctl
    EmbeddedIntoEncrypted(String),
    /// The stream into the named snapshot failed its checksum, or ended early ("checksum mismatch", "incomplete
    /// stream"). A resumable receive kept what it had received, which the token resumes.
    Incomplete {
        /// The snapshot.
        snapshot: String,
        /// Whether the checksum failed, rather than the stream ended.
        checksum: bool,
        /// The `receive_resume_token` of the filesystem or volume, when the receive was resumable and kept a
        /// partial state.
        resume_token: Option<String>,
    },
    /// An incremental stream without large blocks adds to a receive that took them ("incremental send stream
    /// requires -L (--large-block), to match previous receive").
    LargeBlockMismatch,
    /// The stream needs a feature the pool lacks ("pool must be upgraded to receive this stream").
    PoolNeedsUpgrade,
    /// A raw stream's encryption parameters are ones the pool does not support ("stream uses crypto parameters not
    /// compatible with this pool").
    CryptoNotSupported,
    /// The named filesystem or volume's quota is exceeded ("destination space quota exceeded").
    QuotaExceeded(String),
    /// A raw incremental stream's source snapshot has no IV set GUID ("IV set guid missing").
    IvsetGuidMissing,
    /// A raw incremental stream's source snapshot has another IV set GUID than the destination's ("IV set guid
    /// mismatch").
    IvsetGuidMismatch,
    /// A raw stream lacks the flag of spill blocks ("Spill block flag missing for raw send").
    SpillBlockFlagMissing,
    /// The named filesystem or volume holds the partial state of a resumable receive, which another receive must
    /// resume or abort first ("destination contains partially-complete state from \"zfs receive -s\"").
    PartiallyComplete(String),
    /// The streams were received, but a forced receive of a compound stream could not destroy, rename or promote
    /// the named filesystems, volumes and snapshots, or fix their encryption roots, to match it, which leaves them
    /// as they are or under a temporary `recv-` name. Nothing was mounted, as `zfs receive` mounts nothing then.
    Untidy(Vec<String>),
    /// The named filesystem or volume holds no partial state of a resumable receive to abort ("does not have any
    /// resumable receive state to abort").
    NoResumableState(String),
    /// A resume token cannot be decoded.
    BadResumeToken(TokenError),
    /// A resume token is of a redacted stream, which the crate does not send.
    RedactedResume,
    /// No snapshot has the GUID of the named snapshot that a resume token's stream sent, nor its name ("'%s' used
    /// in the initial send no longer exists").
    ResumeSnapshotGone(String),
    /// The named snapshot that a resume token's stream sent has another GUID now, and none has its GUID ("'%s' is
    /// no longer the same snapshot used in the initial send").
    ResumeSnapshotChanged(String),
    /// No snapshot or bookmark has the given GUID of the incremental source of a resume token's stream
    /// ("incremental source %#llx no longer exists").
    ResumeSourceGone(u64),
}

impl From<StreamError> for ReplicationError {
    fn from(e: StreamError) -> Self {
        Self::BadStream(e)
    }
}

impl ReplicationError {
    /// The error number the kernel returns for the case, or that libzfs reports it with.
    pub fn errno(&self) -> Option<Errno> {
        Some(match self {
            Self::Io(e) => return e.raw_os_error().map(Errno),
            Self::BadStream(_) | Self::NeedsRaw(_) => Errno::EINVAL,
            Self::NotEarlier(_) => Errno::EXDEV,
            Self::NoIncrementalSource(_) | Self::MissingSnapshot(_) => Errno::ENOENT,
            Self::KeyNotLoaded(_) => Errno::EACCES,
            Self::NeedsLargeBlocks => Errno::ZFS_ERR_STREAM_LARGE_MICROZAP,
            Self::HeaderTooLarge(_) => Errno::ENOSPC,
            Self::Interrupted => Errno::EINTR,
            Self::Cancelled => Errno::ECANCELED,
            Self::IntermediatesNeedFrom | Self::BookmarkWithMany(_) | Self::DependencyCycle(_) => Errno::EINVAL,
            Self::NotSameFilesystem(_) => Errno::EXDEV,
            Self::SnapshotForMany
            | Self::OriginForCompound
            | Self::ParentNotFilesystem(_)
            | Self::EmbeddedIntoEncrypted(_) => Errno::EINVAL,
            Self::NoOrigin(_)
            | Self::NoCloneOrigin(_)
            | Self::NoDestination(_)
            | Self::NoParent(_)
            | Self::NoResumableState(_)
            | Self::ResumeSnapshotGone(_)
            | Self::ResumeSnapshotChanged(_)
            | Self::ResumeSourceGone(_) => Errno::ENOENT,
            Self::BadResumeToken(_) => Errno::EINVAL,
            Self::RedactedResume => Errno::ENOTSUP,
            Self::NeedsForce(_)
            | Self::HasSnapshots(_)
            | Self::VolumeOverRoot(_)
            | Self::VolumeOverChildren(_)
            | Self::IsClone(_)
            | Self::Exists(_) => Errno::EEXIST,
            Self::ResumeExists(_) => Errno::ZFS_ERR_RESUME_EXISTS,
            Self::RawOverUnencrypted(_) | Self::ForceOverEncrypted(_) => Errno::EINVAL,
            Self::SourceMismatch(_) => Errno::ENODEV,
            Self::Modified(_) => Errno::ETXTBSY,
            Self::NewKeyFailed(_) | Self::KeyMismatch(_) => Errno::EACCES,
            Self::Incomplete { checksum: true, .. } => Errno::ECKSUM,
            Self::Incomplete { checksum: false, .. } => Errno::ZFS_ERR_STREAM_TRUNCATED,
            Self::LargeBlockMismatch => Errno::ZFS_ERR_STREAM_LARGE_BLOCK_MISMATCH,
            Self::PoolNeedsUpgrade => Errno::ENOTSUP,
            Self::CryptoNotSupported => Errno::ZFS_ERR_CRYPTO_NOTSUP,
            Self::QuotaExceeded(_) => Errno::EDQUOT,
            Self::IvsetGuidMissing => Errno::ZFS_ERR_FROM_IVSET_GUID_MISSING,
            Self::IvsetGuidMismatch => Errno::ZFS_ERR_FROM_IVSET_GUID_MISMATCH,
            Self::SpillBlockFlagMissing => Errno::ZFS_ERR_SPILL_BLOCK_FLAG_MISSING,
            Self::PartiallyComplete(_) => Errno::EBUSY,
            Self::Untidy(_) => Errno::EAGAIN,
        })
    }
}

impl fmt::Display for ReplicationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "the stream failed: {e}"),
            Self::BadStream(e) => e.fmt(f),
            Self::NotEarlier(from) => write!(f, "{from:?} is not an earlier snapshot from the same fs"),
            Self::NoIncrementalSource(from) => write!(f, "incremental source {from:?} does not exist"),
            Self::MissingSnapshot(snapshot) => write!(f, "snapshot {snapshot:?} does not exist"),
            Self::NeedsRaw(resource) => {
                write!(
                    f,
                    "encrypted dataset {resource:?} may not be sent with properties without the raw flag"
                )
            }
            Self::KeyNotLoaded(resource) => write!(f, "the key of {resource:?} must be loaded"),
            Self::NeedsLargeBlocks => f.write_str("source snapshot contains large microzaps, which need large blocks"),
            Self::HeaderTooLarge(len) => write!(
                f,
                "the size of the list of snapshots and properties ({len} bytes) is too large to be received"
            ),
            Self::Interrupted => f.write_str("signal received"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::IntermediatesNeedFrom => f.write_str("intermediate snapshots need an incremental source"),
            Self::DependencyCycle(names) => write!(
                f,
                "cannot send {} in a replication stream, since each waits for another of them",
                names.join(", ")
            ),
            Self::BookmarkWithMany(from) => {
                write!(f, "multiple snapshots cannot be sent from the bookmark {from:?}")
            }
            Self::NotSameFilesystem(from) => write!(f, "incremental source {from:?} must be in same filesystem"),
            Self::SnapshotForMany => f.write_str("cannot specify snapshot name for multi-snapshot stream"),
            Self::OriginForCompound => f.write_str("a compound stream cannot be received as a clone of an origin"),
            Self::NoOrigin(origin) => write!(f, "the origin {origin:?} does not exist"),
            Self::NoCloneOrigin(snapshot) => write!(f, "local origin for clone {snapshot:?} does not exist"),
            Self::NeedsForce(resource) => write!(f, "destination {resource:?} exists; overwriting it takes force"),
            Self::HasSnapshots(snapshot) => {
                write!(
                    f,
                    "destination has snapshots (eg. {snapshot:?}); they must be destroyed to overwrite it"
                )
            }
            Self::VolumeOverRoot(resource) => {
                write!(
                    f,
                    "destination {resource:?} is the root dataset; cannot overwrite with a ZVOL"
                )
            }
            Self::VolumeOverChildren(child) => {
                write!(
                    f,
                    "destination has children (eg. {child:?}); cannot overwrite with a ZVOL"
                )
            }
            Self::ResumeExists(resource) => {
                write!(f, "resuming recv on existing destination {resource:?} takes force")
            }
            Self::IsClone(resource) => write!(f, "destination {resource:?} is a clone; it must be destroyed first"),
            Self::RawOverUnencrypted(resource) => write!(
                f,
                "cannot perform raw receive on top of existing unencrypted dataset {resource:?}"
            ),
            Self::ForceOverEncrypted(resource) => write!(
                f,
                "zfs receive -F cannot be used to destroy an encrypted filesystem or overwrite an unencrypted one \
                 with an encrypted one ({resource:?})"
            ),
            Self::NoDestination(resource) => write!(f, "destination {resource:?} does not exist"),
            Self::NoParent(parent) => write!(f, "parent {parent:?} does not exist"),
            Self::ParentNotFilesystem(parent) => write!(f, "parent {parent:?} is not a filesystem"),
            Self::SourceMismatch(resource) => {
                write!(
                    f,
                    "most recent snapshot of {resource:?} does not match incremental source"
                )
            }
            Self::Modified(resource) => {
                write!(
                    f,
                    "destination {resource:?} has been modified since most recent snapshot"
                )
            }
            Self::Exists(resource) => write!(f, "destination {resource:?} already exists"),
            Self::NewKeyFailed(resource) => write!(f, "failed to create encryption key for {resource:?}"),
            Self::KeyMismatch(resource) => {
                write!(f, "encryption key does not match existing key of {resource:?}")
            }
            Self::EmbeddedIntoEncrypted(resource) => write!(
                f,
                "incompatible embedded data stream feature with encrypted receive into {resource:?}"
            ),
            Self::Incomplete {
                snapshot,
                checksum,
                resume_token,
            } => match resume_token {
                Some(token) => write!(
                    f,
                    "checksum mismatch or incomplete stream into {snapshot:?}; partially received snapshot is \
                     saved, and zfs send -t {token} resumes it"
                ),
                None if *checksum => write!(f, "checksum mismatch in the stream into {snapshot:?}"),
                None => write!(f, "incomplete stream into {snapshot:?}"),
            },
            Self::LargeBlockMismatch => {
                f.write_str("incremental send stream requires -L (--large-block), to match previous receive")
            }
            Self::PoolNeedsUpgrade => f.write_str("pool must be upgraded to receive this stream"),
            Self::CryptoNotSupported => f.write_str("stream uses crypto parameters not compatible with this pool"),
            Self::QuotaExceeded(resource) => write!(f, "destination {resource:?} space quota exceeded"),
            Self::IvsetGuidMissing => f.write_str("IV set guid missing"),
            Self::IvsetGuidMismatch => f.write_str("IV set guid mismatch"),
            Self::SpillBlockFlagMissing => f.write_str("spill block flag missing for raw send"),
            Self::PartiallyComplete(resource) => write!(
                f,
                "destination {resource:?} contains partially-complete state from \"zfs receive -s\""
            ),
            Self::Untidy(names) => write!(
                f,
                "received, but could not destroy, rename or promote {} to match the stream",
                names.join(", ")
            ),
            Self::NoResumableState(resource) => {
                write!(f, "{resource:?} does not have any resumable receive state to abort")
            }
            Self::BadResumeToken(e) => e.fmt(f),
            Self::RedactedResume => f.write_str("the resume token is of a redacted stream, which is not sent"),
            Self::ResumeSnapshotGone(snapshot) => {
                write!(f, "{snapshot:?} used in the initial send no longer exists")
            }
            Self::ResumeSnapshotChanged(snapshot) => {
                write!(
                    f,
                    "{snapshot:?} is no longer the same snapshot used in the initial send"
                )
            }
            Self::ResumeSourceGone(guid) => write!(f, "incremental source {guid:#x} no longer exists"),
        }
    }
}
