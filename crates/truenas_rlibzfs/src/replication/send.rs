// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::FileTypeExt;
use std::sync::atomic::{AtomicU64, Ordering};

use truenas_zfs_ioctl::{
    Errno, Error as IoctlError, HoldArgs, PoolGetPropsArgs, SendFlags, SendSpaceArgs, block_broken_pipe,
};

use super::error::ReplicationError;
use super::header::{Gather, StreamFs, StreamHeader, by_snapshot_guid, gather, txg_of};
use super::progress::SendProgress;
use super::recv::replication;
use super::stream::{Begin, StreamFeatures, end_record, write_compound_header};
use crate::error::Error;
use crate::pool::SPA_VERSION_USERREFS;
use crate::props::{ZfsTypes, prop_number};
use crate::resource::name::check_name;
use crate::resource::{NameError, ResourceRefusal, resource_refused};
use crate::zfs::Zfs;

/// The most that the header of a compound stream may take when packed natively, which is what libzfs receives
/// (`libzfs_max_nvlist`, `lib/libzfs/libzfs_util.c`).
pub(crate) const MAX_HEADER_LEN: usize = 64 << 20;

static HOLD_SEQ: AtomicU64 = AtomicU64::new(0);

/// A stream in the terms of `zfs send`: the snapshot, its incremental source, and what the stream carries. Its
/// default is a full stream of one snapshot and nothing else, with its name still to be given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SendStream<'a> {
    /// The snapshot to send, by its full name.
    pub snapshot: &'a str,
    /// The incremental source (`-i`): an earlier snapshot of the same filesystem or volume, or of the one it was
    /// cloned from or that one's origin, by its full name, or a bookmark of one. `@name` and `#name` name a snapshot
    /// or bookmark of the snapshot's own filesystem or volume, as `zfs send` takes them. `None` sends the whole
    /// snapshot.
    pub from_name: Option<&'a str>,
    /// Each snapshot after `from_name` up to `snapshot` as a stream of its own (`-I`), all in one compound stream. It
    /// takes a `from_name`, which must be a snapshot of the same filesystem or volume, or its origin.
    pub intermediates: bool,
    /// The filesystem or volume, each beneath it and their properties and snapshots (`-R`), in one compound stream
    /// that a receive turns into the same tree. Without `from_name` it carries every snapshot up to `snapshot`. With
    /// it, only the snapshots after `from_name`, or with `intermediates` each one between, and a filesystem or volume
    /// that lacks `from_name` goes whole, or from its origin.
    pub replicate: bool,
    /// The properties of the filesystem or volume (`-p`), in a compound stream. `replicate` carries them anyway.
    pub properties: bool,
    /// Blocks larger than 128 KiB as they are (`-L`). Without it the kernel splits them.
    pub large_blocks: bool,
    /// Blocks whose data fits in their block pointer as embedded records (`-e`).
    pub embed_data: bool,
    /// Blocks as they are compressed on disk (`-c`).
    pub compressed: bool,
    /// Blocks of an encrypted filesystem or volume as they are on disk (`-w`), which a receive keeps encrypted with
    /// the same key. As with `zfs send -w`, it implies `large_blocks`, `embed_data` and `compressed`.
    pub raw: bool,
}

impl SendStream<'_> {
    pub(super) fn is_compound(&self) -> bool {
        self.replicate || self.intermediates || self.properties
    }

    fn is_single(&self) -> bool {
        !(self.replicate || self.intermediates)
    }

    fn flags(&self) -> SendFlags {
        let mut flags = SendFlags::empty();
        flags.set(SendFlags::LARGE_BLOCK, self.large_blocks || self.raw);
        flags.set(SendFlags::EMBED_DATA, self.embed_data || self.raw);
        flags.set(SendFlags::COMPRESS, self.compressed || self.raw);
        flags.set(SendFlags::RAW, self.raw);
        flags
    }
}

/// What [`Zfs::send`] writes, and where.
#[derive(Clone, Copy, Debug)]
pub struct SendArgs<'a> {
    /// The stream.
    pub stream: SendStream<'a>,
    /// Where the stream goes, which must be open for writing: a pipe, a file, a socket or `/dev/null`. The kernel
    /// writes only to a descriptor whose file it can write from inside the kernel, which since Linux 5.10 leaves out
    /// character devices, so anything but a pipe goes through a pipe of the call's own and a thread that copies it,
    /// as libzfs does (`lzc_send_wrapper`, `lib/libzfs_core/libzfs_core.c`). A descriptor in non-blocking mode fails
    /// the send once a write to it would block.
    pub output: BorrowedFd<'a>,
    /// Where another thread can read how far the send has got. Each stream's size is estimated first, which for a
    /// stream from a bookmark walks its blocks.
    pub progress: Option<&'a SendProgress>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Substream {
    pub(crate) snapshot: String,
    pub(crate) from: Option<String>,
    pub(crate) estimate_from: Option<String>,
}

impl Substream {
    fn space(&self, flags: SendFlags) -> SendSpaceArgs<'_> {
        SendSpaceArgs {
            snapshot: &self.snapshot,
            from: self.estimate_from.as_deref(),
            flags,
            ..Default::default()
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub(crate) streams: Vec<Substream>,
    pub(crate) holds: Vec<String>,
    pub(crate) missing: Vec<ReplicationError>,
    pub(crate) seen_to: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct PlanArgs<'a> {
    pub(crate) fs: &'a str,
    pub(crate) origin: Option<&'a str>,
    pub(crate) from: Option<&'a str>,
    pub(crate) to: &'a str,
    pub(crate) replicate: bool,
    pub(crate) doall: bool,
    pub(crate) fromorigin: bool,
}

struct Planner<'a> {
    tree: &'a Zfs,
    args: PlanArgs<'a>,
    index: HashMap<u64, (usize, &'a str)>,
    clone_origins: HashSet<u64>,
    plan: Plan,
    seen_from: bool,
    prevsnap: Option<String>,
}

/// Works out the streams of a send of intermediate snapshots or of a replication, as `dump_filesystems`,
/// `dump_filesystem` and `dump_snapshot` do (`lib/libzfs/libzfs_sendrecv.c`).
pub(crate) fn plan(tree: &Zfs, args: PlanArgs<'_>, fss: &[StreamFs]) -> Result<Plan, Error> {
    let index = by_snapshot_guid(fss);
    let clone_origins = fss
        .iter()
        .filter_map(|fs| fs.origin)
        .filter(|origin| index.contains_key(origin))
        .collect();
    let mut planner = Planner {
        tree,
        args,
        index,
        clone_origins,
        plan: Plan::default(),
        seen_from: false,
        prevsnap: None,
    };
    if !args.replicate {
        planner.filesystem(args.fs, args.origin)?;
        return Ok(planner.plan);
    }
    let mut sent = vec![false; fss.len()];
    loop {
        let mut again = false;
        let mut progress = false;
        for (i, fs) in fss.iter().enumerate() {
            if sent[i] {
                continue;
            }
            let waits_on = |guid: u64| planner.index.get(&guid).is_some_and(|&(j, _)| !sent[j]);
            if fs.parent_from != 0 && waits_on(fs.parent_from) || fs.origin.is_some_and(waits_on) {
                again = true;
                continue;
            }
            planner.replicated(fs);
            sent[i] = true;
            progress = true;
        }
        if !again {
            return Ok(planner.plan);
        }
        if !progress {
            let waiting = fss
                .iter()
                .zip(&sent)
                .filter(|&(_, &sent)| !sent)
                .map(|(fs, _)| fs.name.clone())
                .collect();
            let snapshot = format!("{}@{}", args.fs, args.to);
            return Err(replication(&snapshot, ReplicationError::DependencyCycle(waiting)));
        }
    }
}

impl Planner<'_> {
    fn filesystem(&mut self, fs: &str, origin: Option<&str>) -> Result<(), Error> {
        let args = self.args;
        let to = format!("{fs}@{}", args.to);
        if self.tree.snapshot_stats(&to)?.is_none() {
            self.plan.missing.push(ReplicationError::MissingSnapshot(to));
            return Ok(());
        }
        let (min, max) = (txg_of(self.tree, fs, args.from)?, txg_of(self.tree, fs, Some(args.to))?);
        let sorted: BTreeMap<u64, (String, u64)> = self
            .tree
            .snapshots_between(fs, min, max, false)?
            .into_iter()
            .map(|snap| (snap.creation_txg, (snap.name, snap.guid)))
            .collect();
        let listed: Vec<(String, u64)> = sorted.into_values().collect();
        self.snapshots(fs, origin, false, &listed);
        Ok(())
    }

    fn replicated(&mut self, fs: &StreamFs) {
        let args = self.args;
        let has = |short: &str| {
            fs.listed
                .iter()
                .any(|(name, _)| name.rsplit_once('@').is_some_and(|(_, name)| name == short))
        };
        if !has(args.to) {
            let to = format!("{}@{}", fs.name, args.to);
            self.plan.missing.push(ReplicationError::MissingSnapshot(to));
            return;
        }
        let missing_from = args.from.is_some_and(|from| !has(from));
        self.snapshots(&fs.name, fs.origin_name.as_deref(), missing_from, &fs.listed);
    }

    fn snapshots(&mut self, fs: &str, origin: Option<&str>, missing_from: bool, listed: &[(String, u64)]) {
        let args = self.args;
        let to = format!("{fs}@{}", args.to);
        self.seen_from = args.from.is_none() || missing_from;
        self.plan.seen_to = false;
        self.prevsnap = None;
        for (name, guid) in listed {
            self.snapshot(fs, origin, name, *guid);
        }
        if !self.seen_from {
            let from = format!("{fs}@{}", args.from.unwrap_or_default());
            self.plan.missing.push(ReplicationError::NoIncrementalSource(from));
        } else if !self.plan.seen_to {
            self.plan.missing.push(match args.from {
                Some(from) => ReplicationError::NotEarlier(format!("{fs}@{from}")),
                None => ReplicationError::MissingSnapshot(to),
            });
        }
    }

    fn snapshot(&mut self, fs: &str, origin: Option<&str>, name: &str, guid: u64) {
        let args = self.args;
        let short = name.rsplit_once('@').map_or("", |(_, short)| short);
        let is_from = args.from == Some(short);
        if !self.seen_from && is_from {
            self.plan.holds.push(name.to_owned());
            self.seen_from = true;
            self.prevsnap = Some(short.to_owned());
            return;
        }
        if self.plan.seen_to || !self.seen_from {
            return;
        }
        let is_to = args.to == short;
        if is_to {
            self.plan.seen_to = true;
        }
        if !args.doall && !is_from && !is_to {
            let exclude = !args.replicate || (self.index.contains_key(&guid) && !self.clone_origins.contains(&guid));
            if exclude {
                return;
            }
        }
        self.plan.holds.push(name.to_owned());
        let previous = self.prevsnap.as_ref().map(|prev| format!("{fs}@{prev}"));
        let from = match &previous {
            Some(previous) => Some(previous.clone()),
            None if args.fromorigin || args.replicate => origin.map(str::to_owned),
            None => None,
        };
        self.plan.streams.push(Substream {
            snapshot: name.to_owned(),
            from,
            estimate_from: previous,
        });
        self.prevsnap = Some(short.to_owned());
    }
}

fn io_failure(resource: &str, e: io::Error) -> Error {
    replication(resource, ReplicationError::Io(e))
}

/// Whether `earlier` comes before `later` in its history (`snapshot_is_before`), from the `createtxg` of each.
fn is_before(tree: &Zfs, (earlier, earlier_txg): (&str, u64), (later, later_txg): (&str, u64)) -> Result<bool, Error> {
    let fs_of = |name: &str| name.split(['@', '#']).next().unwrap_or(name).to_owned();
    let (mut later, mut later_txg) = (later.to_owned(), later_txg);
    loop {
        if earlier_txg >= later_txg {
            return Ok(false);
        }
        if fs_of(earlier) == fs_of(&later) {
            return Ok(true);
        }
        let Some(origin) = tree.origin(&fs_of(&later))? else {
            return Ok(false);
        };
        if origin == earlier {
            return Ok(true);
        }
        later_txg = tree.snapshot_stats(&origin)?.map_or(u64::MAX, |(_, txg)| txg);
        later = origin;
    }
}

/// Works out a send before anything is written, as `zfs_do_send` (`cmd/zfs/zfs_main.c`) and the libzfs calls it
/// makes do.
fn send_job(tree: &Zfs, stream: &SendStream<'_>) -> Result<SendJob, Error> {
    check_name(stream.snapshot, ZfsTypes::SNAPSHOT, false)?;
    let (fs, to) = stream.snapshot.split_once('@').expect("a snapshot name");
    let from = stream.from_name.map(|from| match from.chars().next() {
        Some('@' | '#') => format!("{fs}{from}"),
        _ => from.to_owned(),
    });
    if let Some(from) = &from {
        check_name(from, ZfsTypes::SNAPSHOT.union(ZfsTypes::BOOKMARK), false)?;
        if !from.contains(['@', '#']) {
            return Err(resource_refused(
                from,
                ResourceRefusal::BadName(NameError::MissingSnapshotDelimiter),
            ));
        }
    }
    let Some((_, to_txg)) = tree.snapshot_stats(stream.snapshot)? else {
        return Err(replication(
            stream.snapshot,
            ReplicationError::MissingSnapshot(stream.snapshot.to_owned()),
        ));
    };
    if stream.is_single() {
        return single_job(tree, stream, (fs, to_txg), from);
    }
    if stream.intermediates && from.is_none() {
        return Err(replication(stream.snapshot, ReplicationError::IntermediatesNeedFrom));
    }
    let top = tree.filesystem(fs)?.ok_or_else(|| {
        replication(
            stream.snapshot,
            ReplicationError::MissingSnapshot(stream.snapshot.to_owned()),
        )
    })?;
    let mut fromorigin = false;
    let mut fromsnap = None;
    if let Some(from) = &from {
        if from.contains('#') {
            return Err(replication(
                stream.snapshot,
                ReplicationError::BookmarkWithMany(from.clone()),
            ));
        }
        if top.origin.as_deref() == Some(from.as_str()) {
            fromorigin = true;
        } else {
            match from.split_once('@') {
                Some((from_fs, short)) if from_fs == fs => fromsnap = Some(short.to_owned()),
                _ => {
                    return Err(replication(
                        stream.snapshot,
                        ReplicationError::NotSameFilesystem(from.clone()),
                    ));
                }
            }
            if tree.snapshot_stats(from)?.is_none() {
                return Err(replication(
                    stream.snapshot,
                    ReplicationError::NoIncrementalSource(from.clone()),
                ));
            }
        }
    }
    let doall = stream.intermediates || (stream.replicate && fromsnap.is_none());
    let header = match stream.replicate || stream.properties {
        true => Some(header_of(
            tree,
            &Gather {
                fs,
                from: fromsnap.as_deref(),
                to: Some(to),
                recursive: stream.replicate,
                raw: stream.raw,
                doall,
                replicate: stream.replicate,
                props: stream.properties,
                snapshot_props: true,
            },
        )?),
        false => None,
    };
    let fss = header.as_ref().map_or(&[][..], |header| &header.fss);
    let plan = plan(
        tree,
        PlanArgs {
            fs,
            origin: top.origin.as_deref(),
            from: fromsnap.as_deref(),
            to,
            replicate: stream.replicate,
            doall,
            fromorigin,
        },
        fss,
    )?;
    if !plan.seen_to {
        let reason = plan
            .missing
            .into_iter()
            .next()
            .unwrap_or_else(|| ReplicationError::MissingSnapshot(stream.snapshot.to_owned()));
        return Err(replication(stream.snapshot, reason));
    }
    Ok(SendJob {
        header: header.map(|header| pack_header(stream.snapshot, header)).transpose()?,
        plan,
    })
}

fn single_job(
    tree: &Zfs,
    stream: &SendStream<'_>,
    (fs, to_txg): (&str, u64),
    from: Option<String>,
) -> Result<SendJob, Error> {
    if let Some(from) = &from
        && from.contains('@')
    {
        let Some((_, from_txg)) = tree.snapshot_stats(from)? else {
            return Err(replication(
                stream.snapshot,
                ReplicationError::NoIncrementalSource(from.clone()),
            ));
        };
        if !is_before(tree, (from, from_txg), (stream.snapshot, to_txg))? {
            return Err(replication(stream.snapshot, ReplicationError::NotEarlier(from.clone())));
        }
    }
    let header = match stream.properties {
        true => {
            let to = stream.snapshot.split_once('@').map_or("", |(_, to)| to);
            let header = header_of(
                tree,
                &Gather {
                    fs,
                    from: None,
                    to: Some(to),
                    recursive: false,
                    raw: stream.raw,
                    doall: false,
                    replicate: false,
                    props: true,
                    snapshot_props: true,
                },
            )?;
            Some(pack_header(stream.snapshot, header)?)
        }
        false => None,
    };
    Ok(SendJob {
        header,
        plan: Plan {
            streams: vec![Substream {
                snapshot: stream.snapshot.to_owned(),
                estimate_from: from.clone(),
                from,
            }],
            ..Plan::default()
        },
    })
}

fn header_of(tree: &Zfs, args: &Gather<'_>) -> Result<StreamHeader, Error> {
    Ok(StreamHeader {
        from: args.from.map(str::to_owned),
        to: args.to.unwrap_or_default().to_owned(),
        recursive: args.recursive,
        raw: args.raw,
        fss: gather(tree, args)?,
    })
}

fn pack_header(snapshot: &str, header: StreamHeader) -> Result<Vec<u8>, Error> {
    let list = header.into_nvlist();
    let len = list.packed_size().unwrap_or(usize::MAX);
    if len > MAX_HEADER_LEN {
        return Err(replication(snapshot, ReplicationError::HeaderTooLarge(len)));
    }
    list.pack_xdr()
        .map_err(|_| replication(snapshot, ReplicationError::HeaderTooLarge(len)))
}

pub(super) enum Output<'a> {
    Pipe(File, BorrowedFd<'a>),
    Wrapped(io::PipeWriter),
}

impl Output<'_> {
    pub(super) fn as_fd(&self) -> BorrowedFd<'_> {
        match self {
            Self::Pipe(_, fd) => *fd,
            Self::Wrapped(writer) => writer.as_fd(),
        }
    }
}

impl Write for Output<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self {
            Self::Pipe(file, _) => file.write(bytes),
            Self::Wrapped(writer) => writer.write(bytes),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn spawn_writer<'scope, T: Send + 'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    f: impl FnOnce() -> T + Send + 'scope,
) -> std::thread::ScopedJoinHandle<'scope, T> {
    scope.spawn(move || {
        let _ = block_broken_pipe();
        f()
    })
}

/// Runs `f` with a descriptor the kernel can write the stream to, as `lzc_send_wrapper` picks it. That is `output`
/// itself when it is a pipe, and otherwise a pipe that a thread copies to `output` once a write of nothing has found
/// `output` open for writing.
pub(super) fn with_output<R>(
    resource: &str,
    output: BorrowedFd<'_>,
    f: impl FnOnce(&mut Output<'_>) -> Result<R, Error>,
) -> Result<R, Error> {
    let file = File::from(output.try_clone_to_owned().map_err(|e| io_failure(resource, e))?);
    if file
        .metadata()
        .map_err(|e| io_failure(resource, e))?
        .file_type()
        .is_fifo()
    {
        return f(&mut Output::Pipe(file, output));
    }
    (&file).write(&[]).map_err(|e| io_failure(resource, e))?;
    let (mut reader, writer) = io::pipe().map_err(|e| io_failure(resource, e))?;
    std::thread::scope(|scope| {
        let copier = spawn_writer(scope, move || {
            let mut file = file;
            io::copy(&mut reader, &mut file)
        });
        let mut out = Output::Wrapped(writer);
        let result = f(&mut out);
        drop(out);
        let copied = copier.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        match (result, copied) {
            (Ok(_), Err(e)) => Err(io_failure(resource, e)),
            (Err(e), Err(copy)) if e.errno() == Some(Errno::EPIPE) => Err(io_failure(resource, copy)),
            (result, _) => result,
        }
    })
}

impl Zfs {
    /// Writes a send stream to [`SendArgs::output`] as `zfs send` writes it, byte for byte: one snapshot's stream
    /// (`ZFS_IOC_SEND_NEW`), or a compound stream of a header that lists the filesystems, volumes, snapshots and
    /// properties sent, then each snapshot's stream, as [`SendStream`] describes. The call returns once all of it
    /// is written.
    ///
    /// A compound stream of more than one snapshot holds each snapshot it sends, and each incremental source, with
    /// the tag `.send-<pid>-<n>` until it is done, as `zfs send` does, unless the pool is read-only. The holds go
    /// with a descriptor of their own (`ZfsDevice::cleanup_fd`), which a child process forked meanwhile keeps open
    /// until it execs or exits.
    ///
    /// The kernel signals `SIGPIPE` to the calling thread when the reader of a pipe goes away, which ends a process
    /// that neither ignores nor blocks it. Rust programs and Python ignore it, and a thread can block it for itself
    /// with [`block_broken_pipe`]. For an output that is not a pipe, the thread that
    /// copies to it blocks it, and the calling thread gets it when that copy fails.
    ///
    /// # Errors
    ///
    /// [`Error::Replication`] with [`ReplicationError::NotEarlier`] for an incremental source that is not an earlier
    /// snapshot of the same history, [`ReplicationError::NoIncrementalSource`] for one that does not exist,
    /// [`ReplicationError::MissingSnapshot`] for a snapshot that does not exist, or that a recursive send lacks of a
    /// filesystem or volume beneath, [`ReplicationError::NeedsRaw`] for properties of an encrypted filesystem or volume
    /// without `raw`, [`ReplicationError::DependencyCycle`] for a replication whose filesystems and volumes cannot be
    /// put in an order to send them, before anything is written, [`ReplicationError::KeyNotLoaded`],
    /// [`ReplicationError::NeedsLargeBlocks`], [`ReplicationError::Interrupted`] for a signal and
    /// [`ReplicationError::Io`] when the stream cannot be written, as when the reader goes away. A failed stream ends
    /// the send there. The compound stream's last record is still written after it for a send with
    /// [`SendStream::replicate`] or [`SendStream::intermediates`], as `zfs send` writes it. [`Error::ResourceRefused`]
    /// for a name that cannot be a snapshot's or an incremental source's, and [`Error::Ioctl`] for what else the kernel
    /// refuses.
    pub fn send(&self, args: &SendArgs<'_>) -> Result<(), Error> {
        let stream = &args.stream;
        let job = send_job(self, stream)?;
        with_output(stream.snapshot, args.output, |out| {
            self.run_send(stream, job, out, args.progress)
        })
    }

    /// The size [`Zfs::send`] would write for `stream`, as `zfs send -nP` estimates it: the kernel's estimate of each
    /// snapshot's stream (`ZFS_IOC_SEND_SPACE`), added up, without the header of a compound stream. The estimate of
    /// a clone's first stream is that of a whole stream, as there.
    ///
    /// # Errors
    ///
    /// As for [`Zfs::send`].
    pub fn estimate_send_size(&self, stream: &SendStream<'_>) -> Result<u64, Error> {
        let job = send_job(self, stream)?;
        let flags = stream.flags();
        let mut total = 0u64;
        for sub in &job.plan.streams {
            let space = self
                .device()
                .send_space(&sub.space(flags))
                .map_err(|e| self.send_failure(e, &sub.snapshot, sub.estimate_from.as_deref()))?;
            total = total.saturating_add(space);
        }
        Ok(total)
    }

    fn run_send(
        &self,
        stream: &SendStream<'_>,
        job: SendJob,
        out: &mut Output<'_>,
        progress: Option<&SendProgress>,
    ) -> Result<(), Error> {
        let snapshot = stream.snapshot;
        let single = stream.is_single();
        let _holds = match !single && !job.plan.holds.is_empty() && self.pool_takes_holds(snapshot)? {
            true => Some(self.hold_for_send(&job.plan.holds)?),
            false => None,
        };
        if stream.is_compound() {
            let payload = job.header.as_deref().unwrap_or_default();
            let len = u32::try_from(payload.len()).expect("a header within the limit");
            let begin = Begin::compound(snapshot.to_owned(), StreamFeatures::empty(), len)
                .encode()
                .ok_or_else(|| resource_refused(snapshot, ResourceRefusal::BadName(NameError::TooLong)))?;
            write_compound_header(out, &begin, payload).map_err(|e| io_failure(snapshot, e))?;
        }
        let flags = stream.flags();
        let count = job.plan.streams.len();
        let mut result = Ok(());
        for (index, sub) in job.plan.streams.iter().enumerate() {
            let send = truenas_zfs_ioctl::SendArgs {
                snapshot: &sub.snapshot,
                from: sub.from.as_deref(),
                fd: out.as_fd(),
                flags,
                resume: None,
                redaction_bookmark: None,
            };
            if let Err(e) = self.send_watched(
                &send,
                &sub.space(flags),
                progress.map(|progress| (progress, index, count)),
            ) {
                result = Err(self.send_failure(e, &sub.snapshot, sub.from.as_deref()));
                break;
            }
        }
        if stream.is_compound() && (result.is_ok() || !single) {
            let ended = out.write_all(&end_record(None)).map_err(|e| io_failure(snapshot, e));
            result = result.and(ended);
        }
        result?;
        match job.plan.missing.into_iter().next() {
            Some(reason) => Err(replication(snapshot, reason)),
            None => Ok(()),
        }
    }

    pub(super) fn send_watched(
        &self,
        send: &truenas_zfs_ioctl::SendArgs<'_>,
        space: &SendSpaceArgs<'_>,
        progress: Option<(&SendProgress, usize, usize)>,
    ) -> Result<(), IoctlError> {
        if let Some((progress, index, count)) = progress {
            let estimate = self.device().send_space(space).ok();
            progress.start(send.snapshot, send.from, send.fd.as_raw_fd(), estimate, index, count);
        }
        let sent = self.device().send(send);
        if let Some((progress, ..)) = progress {
            progress.stop();
        }
        sent
    }

    pub(super) fn send_failure(&self, e: IoctlError, snapshot: &str, from: Option<&str>) -> Error {
        let fs = snapshot.split('@').next().unwrap_or(snapshot);
        let reason = match e.errno() {
            Some(Errno::EXDEV) => ReplicationError::NotEarlier(from.unwrap_or_default().to_owned()),
            Some(Errno::ENOENT | Errno::ESRCH) => match from {
                Some(from) if self.snapshot_stats(snapshot).ok().flatten().is_some() => {
                    ReplicationError::NoIncrementalSource(from.to_owned())
                }
                _ => ReplicationError::MissingSnapshot(snapshot.to_owned()),
            },
            Some(Errno::EACCES) => ReplicationError::KeyNotLoaded(fs.to_owned()),
            Some(Errno::EINTR) => ReplicationError::Interrupted,
            Some(Errno::EPIPE) => ReplicationError::Io(io::Error::from_raw_os_error(Errno::EPIPE.0)),
            Some(Errno::ZFS_ERR_STREAM_LARGE_MICROZAP) => ReplicationError::NeedsLargeBlocks,
            _ => return e.into(),
        };
        replication(snapshot, reason)
    }

    fn pool_takes_holds(&self, snapshot: &str) -> Result<bool, Error> {
        let pool = snapshot.split(['/', '@']).next().unwrap_or(snapshot);
        let props = self.device().pool_get_props(&PoolGetPropsArgs { pool, opt_in: &[] })?;
        Ok(prop_number(&props, "readonly") != Some(1)
            && prop_number(&props, "version").is_none_or(|v| v >= SPA_VERSION_USERREFS))
    }

    fn hold_for_send(&self, snapshots: &[String]) -> Result<truenas_zfs_ioctl::CleanupFd, Error> {
        let seq = HOLD_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let tag = format!(".send-{}-{seq}", std::process::id());
        let holds: Vec<(&str, &str)> = snapshots.iter().map(|name| (name.as_str(), tag.as_str())).collect();
        let cleanup = self.device().cleanup_fd()?;
        self.device().hold(&HoldArgs {
            holds: &holds,
            cleanup: Some(cleanup.as_fd()),
        })?;
        Ok(cleanup)
    }
}

#[derive(Debug)]
struct SendJob {
    header: Option<Vec<u8>>,
    plan: Plan,
}

#[cfg(test)]
mod tests;
