// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Sending, receiving and replicating.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{
    Error, LocalReplicateArgs, LocalStream, NewValue, PropertyNotReceived, ReceiveArgs, ReceiveSummary,
    ReplicationCancel, ReplicationError, ResumeSendArgs, ResumeStream, ResumeToken, SendArgs, SendProgress, SendStatus,
    SendStream,
};

use crate::block::{Arena, Owned};
use crate::call::{Fail, answer, pointer, report, result, status};
use crate::error::rlibzfs_error;
use crate::give::{Give, convert, give, list};
use crate::handle::{library, rlibzfs};
use crate::key::{NewKey, rlibzfs_new_encryption};
use crate::props::rlibzfs_new_prop;
use crate::take::{self, Take, arg, required, take};

/// A stream, in the terms of `zfs send`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_send_stream {
    /// The snapshot to send. It has to be given.
    pub snapshot: *const c_char,
    /// The snapshot or bookmark that an incremental stream starts from, as `zfs send -i` takes it, or NULL for a full
    /// stream.
    pub from_name: *const c_char,
    /// Sends each snapshot after `from_name` too, as `zfs send -I` does.
    pub intermediates: MaybeUninit<bool>,
    /// Sends the filesystem or volume with everything beneath it, their properties and their snapshots, as
    /// `zfs send -R` does.
    pub replicate: MaybeUninit<bool>,
    /// Sends the properties, as `zfs send -p` does.
    pub properties: MaybeUninit<bool>,
    /// Sends blocks larger than 128 KiB as they are, as `zfs send -L` does.
    pub large_blocks: MaybeUninit<bool>,
    /// Sends blocks that are embedded in their block pointers as they are, as `zfs send -e` does.
    pub embed_data: MaybeUninit<bool>,
    /// Sends blocks as they are compressed on disk, as `zfs send -c` does.
    pub compressed: MaybeUninit<bool>,
    /// Sends blocks as they are encrypted on disk, as `zfs send -w` does, which needs no key. It implies the three
    /// above.
    pub raw: MaybeUninit<bool>,
}

impl<'a> Take<SendStream<'a>> for rlibzfs_send_stream {
    unsafe fn take(self) -> Result<SendStream<'a>, Fail> {
        // SAFETY: as the caller says.
        Ok(unsafe {
            take!(&raw const self, rlibzfs_send_stream => SendStream {
                snapshot, from_name, intermediates, replicate, properties, large_blocks, embed_data, compressed, raw,
            })
        })
    }
}

/// The rest of a stream that a resumable receive broke off, in the terms of `zfs send -t`. Its flags add to what the
/// token says of the stream.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_resume_stream {
    /// The `receive_resume_token` property of what was being received. It has to be given.
    pub token: *const c_char,
    /// As in `struct rlibzfs_send_stream`.
    pub large_blocks: MaybeUninit<bool>,
    /// As in `struct rlibzfs_send_stream`.
    pub embed_data: MaybeUninit<bool>,
    /// As in `struct rlibzfs_send_stream`.
    pub compressed: MaybeUninit<bool>,
    /// As in `struct rlibzfs_send_stream`.
    pub raw: MaybeUninit<bool>,
}

impl<'a> Take<ResumeStream<'a>> for rlibzfs_resume_stream {
    unsafe fn take(self) -> Result<ResumeStream<'a>, Fail> {
        // SAFETY: as the caller says.
        Ok(unsafe {
            take!(&raw const self, rlibzfs_resume_stream => ResumeStream {
                token, large_blocks, embed_data, compressed, raw,
            })
        })
    }
}

/// Where a send writes how far it has got, for another thread to read with `rlibzfs_send_status()`.
#[derive(Debug)]
pub struct rlibzfs_send_progress {
    progress: SendProgress,
}

impl<'a> Take<Option<&'a SendProgress>> for *const rlibzfs_send_progress {
    unsafe fn take(self) -> Result<Option<&'a SendProgress>, Fail> {
        // SAFETY: as the caller says.
        Ok(unsafe { self.as_ref() }.map(|given| &given.progress))
    }
}

/// Makes the progress of a send, which only one send at a time can use. The program frees it with `rlibzfs_free()` once
/// the send has returned and no thread reads it any more.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_new_send_progress() -> *mut rlibzfs_send_progress {
    pointer(|| {
        let progress = SendProgress::new();
        Ok(Some(Owned::new(|_| rlibzfs_send_progress { progress }).into_raw()))
    })
}

/// How far a send has got with the stream that it is writing.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_send_status {
    /// The snapshot whose stream it is.
    pub snapshot: *const c_char,
    /// What the stream starts from if it is incremental, or NULL.
    pub from_name: *const c_char,
    /// Bytes written so far.
    pub bytes: u64,
    /// Blocks read so far.
    pub blocks: u64,
    /// The size in bytes that the kernel expects the stream to have.
    pub estimate: u64,
    /// Which stream of the send it is, from 0. A send of several snapshots writes a stream for each.
    pub stream_index: usize,
    /// How many streams the send writes.
    pub stream_count: usize,
}

give!(SendStatus => rlibzfs_send_status { snapshot, from_name, bytes, blocks, estimate, stream_index, stream_count });

/// Reads how far a send has got. It returns NULL with `errno` 0 while the send writes no stream. Only the process that
/// sends can read it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_send_status(
    zfs: *const rlibzfs,
    progress: *const rlibzfs_send_progress,
) -> *mut rlibzfs_send_status {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe {
        let given: Option<&SendProgress> = arg!(progress);
        let given = required(given).map_err(|fail| fail.at("progress"))?;
        let status = given.status(library(zfs)?)?;
        Ok(status.map(|status| Owned::new(|arena| status.give(arena)).into_raw()))
    })
}

/// What `rlibzfs_send()` sends.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_send_args {
    /// The stream.
    pub stream: rlibzfs_send_stream,
    /// The descriptor that the stream goes to. It is open for writing and does not have `O_NONBLOCK`.
    pub output: c_int,
    /// Where another thread can read how far the send has got, or NULL.
    pub progress: *const rlibzfs_send_progress,
}

/// Writes a stream, as `zfs send` does. It returns once all of it is written. The kernel sends `SIGPIPE` to the calling
/// thread when the reader of a pipe goes away, which ends a program that neither ignores nor blocks it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_send(zfs: *const rlibzfs, args: *const rlibzfs_send_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_send_args => SendArgs { stream, output, progress });
        Ok(library(zfs)?.send(&args)?)
    })
}

/// The size in bytes that the kernel expects a stream to have, as `zfs send -nv` prints it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_estimate_send_size(
    zfs: *const rlibzfs,
    stream: *const rlibzfs_send_stream,
    size: *mut u64,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        answer(size, || {
            let stream = take::args(stream).take()?;
            Ok(library(zfs)?.estimate_send_size(&stream)?)
        })
    }
}

/// What `rlibzfs_resume_send()` sends.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_resume_send_args {
    /// The stream.
    pub stream: rlibzfs_resume_stream,
    /// The descriptor that the stream goes to, as for `rlibzfs_send()`.
    pub output: c_int,
    /// Where another thread can read how far the send has got, or NULL.
    pub progress: *const rlibzfs_send_progress,
}

/// Writes the rest of a stream that a resumable receive broke off, as `zfs send -t` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_resume_send(zfs: *const rlibzfs, args: *const rlibzfs_resume_send_args) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let args = take!(args, rlibzfs_resume_send_args => ResumeSendArgs { stream, output, progress });
        Ok(library(zfs)?.resume_send(&args)?)
    })
}

/// What a `receive_resume_token` says about the stream that was being received, and how far that got.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_resume_token {
    /// The snapshot that was sent, by its name where it was sent from.
    pub to_name: *const c_char,
    /// Its GUID.
    pub to_guid: u64,
    /// The GUID of what an incremental stream starts from.
    pub from_guid: u64,
    /// The object that the receive got to.
    pub object: u64,
    /// The offset in that object.
    pub offset: u64,
    /// Bytes received.
    pub bytes: u64,
    /// Whether the stream has large blocks.
    pub large_blocks: bool,
    /// Whether the stream has embedded blocks.
    pub embed_data: bool,
    /// Whether the stream has compressed blocks.
    pub compressed: bool,
    /// Whether the stream is raw.
    pub raw: bool,
    /// Whether the stream sent what a receive that broke off had received.
    pub saved: bool,
    /// The GUIDs of the snapshots that the stream was redacted with, or NULL if it was not redacted.
    pub redact_snaps: *const u64,
    /// How many there are.
    pub num_redact_snaps: usize,
    /// The GUIDs of the snapshots that the bookmark it starts from was redacted with, or NULL if that was not redacted.
    pub book_redact_snaps: *const u64,
    /// How many there are.
    pub num_book_redact_snaps: usize,
}

impl Give for ResumeToken {
    type C = rlibzfs_resume_token;

    fn give(&self, arena: &mut Arena) -> rlibzfs_resume_token {
        let (redact_snaps, num_redact_snaps) = list(self.redact_snaps.as_deref(), arena);
        let (book_redact_snaps, num_book_redact_snaps) = list(self.book_redact_snaps.as_deref(), arena);
        convert!(self, arena, ResumeToken {
            to_name, to_guid, from_guid, object, offset, bytes, large_blocks, embed_data, compressed, raw, saved;
            redact_snaps, book_redact_snaps
        } => rlibzfs_resume_token { redact_snaps, num_redact_snaps, book_redact_snaps, num_book_redact_snaps })
    }
}

/// Decodes a `receive_resume_token`, as `zfs send -nvt` does.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_decode_resume_token(token: *const c_char) -> *mut rlibzfs_resume_token {
    // SAFETY: the caller keeps the header's rules.
    result(|| unsafe {
        let token: &str = arg!(token);
        Ok(ResumeToken::decode(token).map_err(|why| Error::Replication {
            resource: token.to_owned(),
            reason: ReplicationError::BadResumeToken(why),
        })?)
    })
}

/// A property that a receive could not set.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_property_not_received {
    /// The filesystem, volume or snapshot.
    pub resource: *const c_char,
    /// The name of the property.
    pub property: *const c_char,
    /// Why, as a number of `errno.h`.
    pub errnum: c_int,
}

impl Give for PropertyNotReceived {
    type C = rlibzfs_property_not_received;

    fn give(&self, arena: &mut Arena) -> rlibzfs_property_not_received {
        let Self {
            resource,
            property,
            errno,
        } = self;
        rlibzfs_property_not_received {
            resource: resource.give(arena),
            property: property.give(arena),
            errnum: errno.0,
        }
    }
}

/// What a receive did, with what `zfs receive` would warn of.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_receive_summary {
    /// The snapshots received, in the order of the stream.
    pub received: *const *const c_char,
    /// How many there are.
    pub num_received: usize,
    /// The snapshots of the stream that the target had already.
    pub skipped: *const *const c_char,
    /// How many there are.
    pub num_skipped: usize,
    /// The properties that could not be set.
    pub property_errors: *const rlibzfs_property_not_received,
    /// How many there are.
    pub num_property_errors: usize,
    /// The filesystems and volumes that keep properties of an earlier receive, which could not be cleared.
    pub not_cleared: *const *const c_char,
    /// How many there are.
    pub num_not_cleared: usize,
    /// An error for each filesystem that could not be mounted, whose `subject` names it.
    pub not_mounted: *const rlibzfs_error,
    /// How many there are.
    pub num_not_mounted: usize,
    /// Bytes of the stream that the kernel read.
    pub bytes_read: u64,
}

give!(ReceiveSummary => rlibzfs_receive_summary {
    bytes_read;
    received: num_received, skipped: num_skipped, property_errors: num_property_errors, not_cleared: num_not_cleared,
    not_mounted: num_not_mounted,
});

/// What `rlibzfs_receive()` receives.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_receive_args {
    /// The filesystem or volume that the stream makes or adds to, or the snapshot that a stream of one snapshot makes.
    /// What a stream has beneath the filesystem that it sends goes beneath this one. It has to be given.
    pub target: *const c_char,
    /// The descriptor that the stream is read from, up to its last record and no further. It does not have
    /// `O_NONBLOCK`.
    pub input: c_int,
    /// Rolls the target back to the snapshot that an incremental stream starts from, and replaces it with a full stream
    /// when it has no snapshots, as `zfs receive -F` does. A stream of a tree also destroys what its sender destroyed.
    pub force: MaybeUninit<bool>,
    /// Keeps what was received when the receive breaks off, so that `rlibzfs_resume_send()` can send the rest.
    pub resumable: MaybeUninit<bool>,
    /// Mounts nothing, as `zfs receive -u` does.
    pub no_mount: MaybeUninit<bool>,
    /// The snapshot that the stream of one snapshot becomes a clone of, or NULL.
    pub origin: *const c_char,
    /// Properties to set on what is received, whatever the stream has for them.
    pub props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_props: usize,
    /// The names of properties of the stream that are not received, as `zfs receive -x` takes them. None of them can be
    /// among `props`.
    pub exclude: *const *const c_char,
    /// How many there are.
    pub num_exclude: usize,
    /// The key that makes what is received an encryption root, or NULL. A raw stream keeps the key that it was
    /// encrypted with.
    pub encryption: *const rlibzfs_new_encryption,
}

/// Refuses a property that is both to be set and to be left out.
fn refuse_both(props: &[(&str, NewValue)], exclude: &[&str]) -> Result<(), Fail> {
    match exclude.iter().find(|name| props.iter().any(|(set, _)| set == *name)) {
        Some(name) => Err(Fail::argument(format!("has {name}, which is in props too")).at("exclude")),
        None => Ok(()),
    }
}

unsafe fn receiving<'a>(args: rlibzfs_receive_args, key: Option<&'a NewKey<'_>>) -> Result<ReceiveArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_receive_args {
            target,
            input,
            force,
            resumable,
            no_mount,
            origin,
            props,
            num_props,
            exclude,
            num_exclude,
            encryption: _,
        } = args;
        let no_mount: bool = arg!(no_mount);
        let mut args = ReceiveArgs::new(arg!(target), arg!(input));
        args.force = arg!(force);
        args.resumable = arg!(resumable);
        args.mount = !no_mount;
        args.origin = arg!(origin);
        args.encryption = key.map(NewKey::encryption);
        let (props, exclude) = (arg!(props, num_props), arg!(exclude, num_exclude));
        refuse_both(&props, &exclude)?;
        for (name, value) in props {
            args.set(name, value)?;
        }
        for name in exclude {
            args.exclude(name)?;
        }
        Ok(args)
    }
}

/// Receives a stream, as `zfs receive` does. `summary` gets what it received. When it fails, the snapshots of the
/// stream before the one that failed stay received.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_receive(
    zfs: *const rlibzfs,
    args: *const rlibzfs_receive_args,
    summary: *mut *mut rlibzfs_receive_summary,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        report(summary, || {
            let args = take::args(args);
            let encryption = args.encryption;
            let key: Option<NewKey<'_>> = arg!(encryption);
            Ok(library(zfs)?.receive(&receiving(args, key.as_ref())?)?)
        })
    }
}

/// Discards what a resumable receive kept when it broke off, as `zfs receive -A` does. That is the filesystem or volume
/// itself if the receive made it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_abort_resumable_receive(zfs: *const rlibzfs, resource: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe { Ok(library(zfs)?.abort_resumable_receive(arg!(resource))?) })
}

/// A way for another thread to stop a local replication.
#[derive(Debug)]
pub struct rlibzfs_replication_cancel {
    cancel: ReplicationCancel,
}

impl<'a> Take<Option<&'a ReplicationCancel>> for *const rlibzfs_replication_cancel {
    unsafe fn take(self) -> Result<Option<&'a ReplicationCancel>, Fail> {
        // SAFETY: as the caller says.
        Ok(unsafe { self.as_ref() }.map(|given| &given.cancel))
    }
}

/// Makes a way to stop local replications. The program frees it with `rlibzfs_free()` once they have returned and no
/// thread uses it any more.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_new_replication_cancel() -> *mut rlibzfs_replication_cancel {
    pointer(|| {
        let cancel = ReplicationCancel::new()?;
        Ok(Some(Owned::new(|_| rlibzfs_replication_cancel { cancel }).into_raw()))
    })
}

/// Stops the local replications that were given `cancel`, and any that are given it later. One whose stream had not all
/// been moved fails with `RLIBZFS_E_REPLICATION_CANCELLED`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_cancel_replication(cancel: *const rlibzfs_replication_cancel) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let given: Option<&ReplicationCancel> = arg!(cancel);
        required(given).map_err(|fail| fail.at("cancel"))?.cancel();
        Ok(())
    })
}

/// What `rlibzfs_local_replicate()` replicates. The stream is in one of `stream` and `resumed`. The fields from
/// `target` to `encryption` are those of `struct rlibzfs_receive_args`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_local_replicate_args {
    /// The stream to send, or NULL.
    pub stream: *const rlibzfs_send_stream,
    /// The rest of a stream that broke off, or NULL. What it adds is kept too when it breaks off again, whatever
    /// `resumable` says.
    pub resumed: *const rlibzfs_resume_stream,
    /// The filesystem, volume or snapshot that the stream goes to. It has to be given.
    pub target: *const c_char,
    /// Rolls the target back or replaces it.
    pub force: MaybeUninit<bool>,
    /// Keeps what was received when the replication breaks off.
    pub resumable: MaybeUninit<bool>,
    /// Mounts nothing, as `zfs receive -u` does.
    pub no_mount: MaybeUninit<bool>,
    /// The snapshot that the stream of one snapshot becomes a clone of, or NULL.
    pub origin: *const c_char,
    /// Properties to set on what is received.
    pub props: *const rlibzfs_new_prop,
    /// How many there are.
    pub num_props: usize,
    /// The names of properties of the stream that are not received, none of which can be among `props`.
    pub exclude: *const *const c_char,
    /// How many there are.
    pub num_exclude: usize,
    /// The key that makes what is received an encryption root, or NULL.
    pub encryption: *const rlibzfs_new_encryption,
    /// Where another thread can read how far the send has got, or NULL.
    pub progress: *const rlibzfs_send_progress,
    /// What another thread can stop the replication with, or NULL. A replication that can be stopped is a little
    /// slower.
    pub cancel: *const rlibzfs_replication_cancel,
    /// The size in bytes of the pipe between the send and the receive, or 0 for 1 MiB. The kernel rounds it up. When it
    /// refuses the size, the pipe has 1 MiB.
    pub pipe_size: usize,
}

unsafe fn replicating<'a>(
    args: rlibzfs_local_replicate_args,
    key: Option<&'a NewKey<'_>>,
) -> Result<LocalReplicateArgs<'a>, Fail> {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        let rlibzfs_local_replicate_args {
            stream,
            resumed,
            target,
            force,
            resumable,
            no_mount,
            origin,
            props,
            num_props,
            exclude,
            num_exclude,
            encryption: _,
            progress,
            cancel,
            pipe_size,
        } = args;
        let stream = match (stream.as_ref(), resumed.as_ref()) {
            (Some(stream), None) => LocalStream::New(stream.take().map_err(|fail| fail.at("stream"))?),
            (None, Some(resumed)) => LocalStream::Resumed(resumed.take().map_err(|fail| fail.at("resumed"))?),
            (None, None) => return Err(Fail::argument("is not given, and resumed is not either").at("stream")),
            (Some(_), Some(_)) => return Err(Fail::argument("is given as well as stream").at("resumed")),
        };
        let (resumable, no_mount): (bool, bool) = (arg!(resumable), arg!(no_mount));
        let mut args = LocalReplicateArgs::new(stream, arg!(target));
        args.force = arg!(force);
        args.resumable |= resumable;
        args.mount = !no_mount;
        args.origin = arg!(origin);
        args.encryption = key.map(NewKey::encryption);
        args.progress = arg!(progress);
        args.cancel = arg!(cancel);
        if pipe_size != 0 {
            args.pipe_size = Some(pipe_size);
        }
        let (props, exclude) = (arg!(props, num_props), arg!(exclude, num_exclude));
        refuse_both(&props, &exclude)?;
        for (name, value) in props {
            args.set(name, value)?;
        }
        for name in exclude {
            args.exclude(name)?;
        }
        Ok(args)
    }
}

/// Sends a stream and receives it on this host, as `zfs send | zfs receive` does. `summary` gets what it received.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_local_replicate(
    zfs: *const rlibzfs,
    args: *const rlibzfs_local_replicate_args,
    summary: *mut *mut rlibzfs_receive_summary,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        report(summary, || {
            let args = take::args(args);
            let encryption = args.encryption;
            let key: Option<NewKey<'_>> = arg!(encryption);
            Ok(library(zfs)?.local_replicate(&replicating(args, key.as_ref())?)?)
        })
    }
}

#[cfg(test)]
mod tests;
