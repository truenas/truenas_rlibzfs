// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::io::{self, PipeReader, PipeWriter, Write};
use std::os::fd::AsFd;
use std::sync::atomic::{AtomicBool, Ordering};

use truenas_zfs_ioctl::{Errno, relay, set_pipe_size};

use super::error::ReplicationError;
use super::progress::SendProgress;
use super::recv::{ReceiveArgs, ReceiveSummary, exclude_property, receive_line, replication, set_property};
use super::resume::{ResumeSendArgs, ResumeStream};
use super::send::{SendArgs, SendStream, spawn_writer};
use crate::error::Error;
use crate::props::set::{Changes, NewValue};
use crate::resource::encryption::NewEncryption;
use crate::zfs::Zfs;

const DEFAULT_PIPE_SIZE: usize = 1 << 20;

/// The stream that [`Zfs::local_replicate`] sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalStream<'a> {
    /// A stream as [`Zfs::send`] writes it.
    New(SendStream<'a>),
    /// The rest of a stream that a resumable receive broke off, as [`Zfs::resume_send`] writes it.
    Resumed(ResumeStream<'a>),
}

/// What [`Zfs::local_replicate`] sends, and where and how it receives it.
#[derive(Clone, Debug)]
pub struct LocalReplicateArgs<'a> {
    /// The stream.
    pub stream: LocalStream<'a>,
    /// Where the stream goes, as for [`ReceiveArgs::target`].
    pub target: &'a str,
    /// As [`ReceiveArgs::force`].
    pub force: bool,
    /// As [`ReceiveArgs::resumable`], which [`LocalReplicateArgs::new`] sets for a resumed stream.
    pub resumable: bool,
    /// As [`ReceiveArgs::mount`], which [`LocalReplicateArgs::new`] sets.
    pub mount: bool,
    /// As [`ReceiveArgs::origin`].
    pub origin: Option<&'a str>,
    /// As [`ReceiveArgs::encryption`].
    pub encryption: Option<NewEncryption<'a>>,
    /// Where another thread can read how far the send has got, as for [`SendArgs::progress`].
    pub progress: Option<&'a SendProgress>,
    /// The capacity to ask for the pipe the stream goes through, which the kernel rounds up to a power of two
    /// pages, or `None` to leave it at the kernel's default, 64 KiB with 4 KiB pages. [`LocalReplicateArgs::new`]
    /// asks for 1 MiB, as truenas_pylibzfs does. More helps most with large blocks, at a cost in CPU. The kernel
    /// refuses a caller without `CAP_SYS_RESOURCE` more than `fs.pipe-max-size`, 1 MiB by default. A size it
    /// refuses gives way to 1 MiB, and the pipe keeps the kernel's default when that is refused too.
    pub pipe_size: Option<usize>,
    /// What another thread can cancel the replication with, or `None` for one that runs until its stream ends or
    /// fails. With it, a thread of the call's own moves the stream from the send's pipe to a second pipe, of the
    /// same size, that the receive reads, which costs a `poll` and a `splice` for each part of the stream moved.
    pub cancel: Option<&'a ReplicationCancel>,
    changes: Changes,
    excluded: Vec<String>,
}

/// A way for another thread to stop a [`Zfs::local_replicate`] part way. The call checks it before it starts and
/// each time it moves part of the stream from the send to the receive. A cancel that comes after the whole stream
/// has been moved changes nothing. Once cancelled, it stays cancelled, and each replication given it afterwards
/// stops before it starts.
#[derive(Debug)]
pub struct ReplicationCancel {
    stop: PipeReader,
    signal: PipeWriter,
    cancelled: AtomicBool,
}

impl ReplicationCancel {
    /// A cancel that has not been asked for.
    ///
    /// # Errors
    ///
    /// The error of making the pipe the replication waits on, as when the process has no descriptors left.
    pub fn new() -> io::Result<Self> {
        let (stop, signal) = io::pipe()?;
        Ok(Self {
            stop,
            signal,
            cancelled: AtomicBool::new(false),
        })
    }

    /// Cancels each replication given this that is under way, and each one given it later.
    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::SeqCst) {
            let _ = (&self.signal).write(&[1]);
        }
    }

    /// Whether [`ReplicationCancel::cancel`] was called.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

impl<'a> LocalReplicateArgs<'a> {
    /// A replication of `stream` into `target` that mounts what it receives, with nothing forced, resumable only
    /// when the stream is resumed, no properties set or excluded, no progress, a pipe of 1 MiB, and no cancel.
    pub fn new(stream: LocalStream<'a>, target: &'a str) -> Self {
        Self {
            stream,
            target,
            force: false,
            resumable: matches!(stream, LocalStream::Resumed(_)),
            mount: true,
            origin: None,
            encryption: None,
            progress: None,
            pipe_size: Some(DEFAULT_PIPE_SIZE),
            cancel: None,
            changes: Changes::default(),
            excluded: Vec::new(),
        }
    }

    /// Sets a property on what is received, as [`ReceiveArgs::set`] does.
    ///
    /// # Errors
    ///
    /// Those of [`ReceiveArgs::set`].
    pub fn set(&mut self, property: impl AsRef<str>, value: impl Into<NewValue>) -> Result<&mut Self, Error> {
        set_property(&mut self.changes, &mut self.excluded, property.as_ref(), value.into())?;
        Ok(self)
    }

    /// Leaves a property as the target would have it without the stream, as [`ReceiveArgs::exclude`] does.
    ///
    /// # Errors
    ///
    /// Those of [`ReceiveArgs::exclude`].
    pub fn exclude(&mut self, property: impl AsRef<str>) -> Result<&mut Self, Error> {
        exclude_property(&mut self.changes, &mut self.excluded, property.as_ref())?;
        Ok(self)
    }
}

fn send_line(stream: &LocalStream<'_>) -> String {
    let (flags, what) = match stream {
        LocalStream::New(stream) => {
            let from = match stream.from_name {
                Some(from) if stream.intermediates => format!(" -I {from}"),
                Some(from) => format!(" -i {from}"),
                None => String::new(),
            };
            let flags = [
                (stream.replicate, " -R"),
                (stream.properties, " -p"),
                (stream.large_blocks, " -L"),
                (stream.embed_data, " -e"),
                (stream.compressed, " -c"),
                (stream.raw, " -w"),
            ];
            (flags, format!("{from} {}", stream.snapshot))
        }
        LocalStream::Resumed(stream) => {
            let flags = [
                (false, ""),
                (false, ""),
                (stream.large_blocks, " -L"),
                (stream.embed_data, " -e"),
                (stream.compressed, " -c"),
                (stream.raw, " -w"),
            ];
            (flags, format!(" -t {}", stream.token))
        }
    };
    let flags: String = flags
        .into_iter()
        .filter(|&(set, _)| set)
        .map(|(_, flag)| flag)
        .collect();
    format!("zfs send{flags}{what}")
}

fn sized_pipe(size: Option<usize>) -> io::Result<(PipeReader, PipeWriter)> {
    let (reader, writer) = io::pipe()?;
    if let Some(size) = size
        && set_pipe_size(writer.as_fd(), size).is_err()
    {
        let _ = set_pipe_size(writer.as_fd(), DEFAULT_PIPE_SIZE);
    }
    Ok((reader, writer))
}

fn cut_short(e: &Error) -> bool {
    matches!(
        e,
        Error::Replication {
            reason: ReplicationError::BadStream(_) | ReplicationError::Incomplete { .. },
            ..
        }
    )
}

impl Zfs {
    /// Sends a stream and receives it on this host, as `zfs send | zfs receive` does and as truenas_pylibzfs's
    /// `local_replicate` does in either of its modes: a thread of the call's own sends into a pipe of the size
    /// [`LocalReplicateArgs::pipe_size`] asks for while the calling thread receives from it. Once both are done, it
    /// logs one line to the pool's history in place of the receive's, `zfs send` with `-R`, `-p`, `-L`, `-e`, `-c`
    /// and `-w` for what the stream carries and `-i <from>` or `-I <from>` before the snapshot, or `-t <token>` for
    /// a resumed stream, then ` | ` and the receive's line, as truenas_pylibzfs words it.
    ///
    /// A receive that fails before the stream ends leaves the send writing to a pipe with no reader, which then
    /// fails with `EPIPE`. The threads of the call's own block the `SIGPIPE` the kernel sends with it, as
    /// truenas_pylibzfs's sending thread does.
    ///
    /// # Errors
    ///
    /// Those of [`Zfs::receive`] when the receive fails, and those of [`Zfs::send`] or [`Zfs::resume_send`] when only
    /// the send fails. A target or origin that the receive refuses before it reads anything, and an origin given with a
    /// compound stream, are refused before anything is sent. When both fail, the receive's error is returned, unless
    /// the send failed for a reason of its own and so cut the stream short or left it malformed. A send with
    /// [`SendStream::replicate`] or [`SendStream::intermediates`] that fails part way still writes the compound
    /// stream's last record, as `zfs send` does, and the receive then fails the checksum of the snapshot it was
    /// receiving. A send that fails once the receive is done leaves what it received mounted, and logs nothing. When
    /// the receive was resumable and broke off, the target's `receive_resume_token` says where to resume.
    /// [`Error::Replication`] with [`ReplicationError::Cancelled`] for a replication cancelled before its stream was
    /// all moved, which leaves what was received before as a receive that broke off leaves it, and with
    /// [`ReplicationError::Io`] when a pipe cannot be made or the stream cannot be moved between them.
    pub fn local_replicate(&self, args: &LocalReplicateArgs<'_>) -> Result<ReceiveSummary, Error> {
        let failed = |reason| replication(args.target, reason);
        if args.cancel.is_some_and(ReplicationCancel::is_cancelled) {
            return Err(failed(ReplicationError::Cancelled));
        }
        self.check_receive(args.target, args.origin)?;
        if args.origin.is_some() && matches!(args.stream, LocalStream::New(stream) if stream.is_compound()) {
            return Err(failed(ReplicationError::OriginForCompound));
        }
        let (reader, writer) = sized_pipe(args.pipe_size).map_err(|e| failed(ReplicationError::Io(e)))?;
        let relayed = match args.cancel {
            Some(cancel) => Some((
                sized_pipe(args.pipe_size).map_err(|e| failed(ReplicationError::Io(e)))?,
                cancel,
            )),
            None => None,
        };
        let (stream, progress) = (args.stream, args.progress);
        let (received, sent, moved, line) = std::thread::scope(|scope| {
            let sender = spawn_writer(scope, move || {
                let output = writer.as_fd();
                match stream {
                    LocalStream::New(stream) => self.send(&SendArgs {
                        stream,
                        output,
                        progress,
                    }),
                    LocalStream::Resumed(stream) => self.resume_send(&ResumeSendArgs {
                        stream,
                        output,
                        progress,
                    }),
                }
            });
            let (input, mover) = match relayed {
                Some(((input, to), cancel)) => {
                    let mover = spawn_writer(scope, move || relay(reader.as_fd(), to.as_fd(), cancel.stop.as_fd()));
                    (input, Some(mover))
                }
                None => (reader, None),
            };
            let mut receive = ReceiveArgs::new(args.target, input.as_fd());
            receive.force = args.force;
            receive.resumable = args.resumable;
            receive.mount = args.mount;
            receive.origin = args.origin;
            receive.encryption = args.encryption;
            receive.changes = args.changes.clone();
            receive.excluded = args.excluded.clone();
            let line = format!("{} | {}", send_line(&args.stream), receive_line(&receive));
            let received = self.receive_stream(&receive);
            drop(receive);
            drop(input);
            let moved = mover.map(|mover| mover.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
            let sent = sender.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic));
            (received, sent, moved, line)
        });
        let stopped = match moved {
            Some(Err(Errno::ECANCELED)) => Some(ReplicationError::Cancelled),
            Some(Err(e)) if e != Errno::EPIPE => Some(ReplicationError::Io(io::Error::from_raw_os_error(e.0))),
            _ => None,
        };
        match (received, sent) {
            (Ok(received), Ok(())) => received.finish(self, Some(line)),
            (Ok(received), Err(sent)) => {
                let _ = received.finish(self, None);
                Err(sent)
            }
            (Err(received), sent) if cut_short(&received) => match (stopped, sent) {
                (Some(reason), _) => Err(failed(reason)),
                (None, Err(sent)) if sent.errno() != Some(Errno::EPIPE) => Err(sent),
                (None, _) => Err(received),
            },
            (Err(received), _) => Err(received),
        }
    }
}

#[cfg(test)]
mod tests;
