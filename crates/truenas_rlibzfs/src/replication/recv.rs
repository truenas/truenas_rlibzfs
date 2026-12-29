// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::fs::File;
use std::os::fd::BorrowedFd;

use truenas_zfs_ioctl::{Errno, ObjsetMask, ObjsetStatsArgs};

use super::error::{ReplicationError, StreamError};
use super::header::{StreamFs, StreamHeader, by_snapshot_guid, read_compound_header};
use super::stream::{COMPOUNDSTREAM, ReadBegin, StreamFeatures, read_begin, read_header_end};
use crate::error::Error;
use crate::props::ZfsProp;
use crate::props::ZfsTypes;
use crate::props::set::{
    Changes, NewValue, PropertyRefusal, encode, encode_new, is_inheritable_user_name, is_user_name, refused,
};
use crate::resource::ZfsType;
use crate::resource::encryption::NewEncryption;
use crate::resource::name::{ZFS_MAX_DATASET_NAME_LEN, check_name};
use crate::resource::set::{put_resource_value, resource_rule};
use crate::zfs::Zfs;

mod one;
mod tidy;

/// What [`Zfs::receive`] receives into, and how, with the flags of `zfs receive` that replication tools pass.
#[derive(Clone, Debug)]
pub struct ReceiveArgs<'a> {
    /// Where the stream goes, as `zfs receive` takes it with neither `-d` nor `-e`: the filesystem or volume that a
    /// full stream creates and an incremental stream adds its snapshot to, under the name of the snapshot sent, or
    /// for a stream of one filesystem or volume the snapshot itself. The filesystems and volumes of a compound
    /// stream go beneath it under their names beneath the one sent.
    pub target: &'a str,
    /// The stream, read from where it stands up to its last record and no further, so that what follows it is left
    /// to be read. A descriptor in non-blocking mode fails the receive once a read from it would block.
    pub input: BorrowedFd<'a>,
    /// `-F`: a full stream replaces the filesystem or volume that has the name, if that has no snapshots, and an
    /// incremental stream first rolls the target back to the snapshot it starts from. For a compound stream of an
    /// incremental replication, the snapshots and filesystems the sender no longer has are also destroyed, and the
    /// mounts that renames and destroys move are unmounted by force.
    pub force: bool,
    /// `-s`: what a receive that breaks off has received is kept, and the target's `receive_resume_token` tells a
    /// send where to resume. A resumed stream received without it that breaks off again loses what the receives
    /// before it kept, since the kernel then destroys the partial state.
    pub resumable: bool,
    /// Whether the filesystems received are mounted once the receive is done, and those that a forced receive
    /// unmounted are mounted again, as `zfs receive` mounts them without `-u`. [`ReceiveArgs::new`] sets it.
    pub mount: bool,
    /// `-o origin=`: the snapshot that the stream of one snapshot is received as a clone of, which an incremental
    /// stream must start from. A compound stream is refused with it, since `zfs receive` would ignore it.
    pub origin: Option<&'a str>,
    /// The key of the encryption root that a full stream that is not raw creates, as `zfs receive -o encryption=on
    /// -o keyformat=… -o keylocation=…` gives it. Its `encryption` is `on` unless [`ReceiveArgs::set`] sets it.
    pub encryption: Option<NewEncryption<'a>>,
    pub(super) changes: Changes,
    pub(super) excluded: Vec<String>,
}

impl<'a> ReceiveArgs<'a> {
    /// A receive of the stream on `input` into `target` that mounts what it receives, with nothing forced or
    /// resumable and no properties set or excluded.
    pub fn new(target: &'a str, input: BorrowedFd<'a>) -> Self {
        Self {
            target,
            input,
            force: false,
            resumable: false,
            mount: true,
            origin: None,
            encryption: None,
            changes: Changes::default(),
            excluded: Vec::new(),
        }
    }

    /// Sets a property locally on what is received, by the name of a [`ZfsProp`] or of a user property, which wins
    /// over the value the stream carries (`-o property=value`), with values as for
    /// [`SetResourcePropertiesArgs::set`](crate::SetResourcePropertiesArgs::set). It takes `encryption`, the cipher
    /// of a new filesystem or volume, and replaces what was set or excluded for the property before. Beneath the
    /// target of a compound stream, the property is inherited from the target instead, and a property that does
    /// not apply to a volume or filesystem of the stream is left out for it.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] with [`PropertyRefusal::GivenByArgs`] for `origin`, `keyformat` and
    /// `pbkdf2iters`, which [`ReceiveArgs::origin`] and [`ReceiveArgs::encryption`] give,
    /// [`PropertyRefusal::FromStream`] for `volsize` and `version`, [`PropertyRefusal::CreationOnly`] for the other
    /// properties set only at creation, [`PropertyRefusal::Readonly`] for a read-only one, `refreservation=auto`,
    /// [`PropertyRefusal::TooLongToInherit`] for a user property that beneath a stream's top would be inherited,
    /// and the values that [`SetResourcePropertiesArgs::set`](crate::SetResourcePropertiesArgs::set) refuses.
    pub fn set(&mut self, property: impl AsRef<str>, value: impl Into<NewValue>) -> Result<&mut Self, Error> {
        set_property(&mut self.changes, &mut self.excluded, property.as_ref(), value.into())?;
        Ok(self)
    }

    /// Leaves a property as the target would have it without the stream (`-x property`): a property it inherits is
    /// inherited, and a property that is not inherited is not received. A property set on the target itself stays
    /// as it is. It replaces what was set for the property before, and `encryption` leaves a new filesystem or
    /// volume encrypted as its parent is.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] for an unknown property, `origin`, `volsize`, `version`, the read-only
    /// properties and those set only at creation other than `encryption`, `keyformat` and `pbkdf2iters`, and with
    /// [`PropertyRefusal::TooLongToInherit`] for a user property that the kernel cannot mark inherited.
    pub fn exclude(&mut self, property: impl AsRef<str>) -> Result<&mut Self, Error> {
        exclude_property(&mut self.changes, &mut self.excluded, property.as_ref())?;
        Ok(self)
    }

    pub(super) fn overrides(&self) -> bool {
        !self.changes.is_empty() || !self.excluded.is_empty() || self.encryption.is_some()
    }

    fn names_encryption(&self) -> bool {
        let cipher = ZfsProp::Encryption.name();
        self.encryption.is_some()
            || self.changes.get(cipher).is_some()
            || self.excluded.iter().any(|name| name == cipher)
    }
}

pub(super) fn set_property(
    changes: &mut Changes,
    excluded: &mut Vec<String>,
    name: &str,
    given: NewValue,
) -> Result<(), Error> {
    if is_user_name(name) && !is_inheritable_user_name(name) {
        return Err(refused(name, PropertyRefusal::TooLongToInherit));
    }
    put_resource_value(changes, name, given, receive_value)?;
    excluded.retain(|excluded| excluded != name);
    Ok(())
}

pub(super) fn exclude_property(changes: &mut Changes, excluded: &mut Vec<String>, name: &str) -> Result<(), Error> {
    let refusal = match ZfsProp::from_name(name) {
        Some(ZfsProp::Origin) => Some(PropertyRefusal::GivenByArgs),
        Some(ZfsProp::Volsize | ZfsProp::Version) => Some(PropertyRefusal::FromStream),
        Some(ZfsProp::Encryption | ZfsProp::Keyformat | ZfsProp::Pbkdf2Iters) => None,
        Some(prop) if prop.desc().setonce() => Some(PropertyRefusal::CreationOnly),
        Some(prop) if prop.desc().readonly() => Some(PropertyRefusal::Readonly),
        Some(_) => None,
        None if is_inheritable_user_name(name) => None,
        None if is_user_name(name) => Some(PropertyRefusal::TooLongToInherit),
        None => Some(PropertyRefusal::Unknown),
    };
    if let Some(reason) = refusal {
        return Err(refused(name, reason));
    }
    changes.remove(name);
    if !excluded.iter().any(|excluded| excluded == name) {
        excluded.push(name.to_owned());
    }
    Ok(())
}

fn receive_value(prop: ZfsProp, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    match prop {
        ZfsProp::Origin | ZfsProp::Keyformat | ZfsProp::Pbkdf2Iters => Err(PropertyRefusal::GivenByArgs),
        ZfsProp::Volsize | ZfsProp::Version => Err(PropertyRefusal::FromStream),
        ZfsProp::Encryption => encode_new(prop, value),
        _ => match encode(prop, value)? {
            NewValue::Text(auto) if prop == ZfsProp::Refreservation && auto == "auto" => Err(
                PropertyRefusal::BadValue("auto is worked out only for a volume created or resized"),
            ),
            value => resource_rule(prop, value),
        },
    }
}

/// A property that a receive could not set, which `zfs receive` warns of rather than failing for ("cannot receive
/// %s property on %s").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropertyNotReceived {
    /// The filesystem, volume or snapshot.
    pub resource: String,
    /// The property.
    pub property: String,
    /// Why the kernel could not set it, or `ENAMETOOLONG` for a name too long for the kernel to store a received
    /// value under, or to read the resource's properties once it has, which is left out of what it is sent.
    pub errno: Errno,
}

/// What a receive did, besides what it failed for: the warnings of `zfs receive`, which leave its exit status as
/// it is.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Debug, Default)]
pub struct ReceiveSummary {
    /// Each snapshot received, in the order of the stream.
    pub received: Vec<String>,
    /// Each snapshot of the stream that the target had already, under the GUID sent, and that was read past.
    pub skipped: Vec<String>,
    /// Each property the kernel could not set, of those the stream carries and those the arguments set. For a
    /// snapshot of a compound stream before the last, `refquota` is left out, which only the last snapshot needs.
    pub property_errors: Vec<PropertyNotReceived>,
    /// Each filesystem or volume whose properties received before could not be cleared (`ZPROP_ERR_NOCLEAR`).
    pub not_cleared: Vec<String>,
    /// Each filesystem that could not be mounted, as [`Error::NotMounted`].
    pub not_mounted: Vec<Error>,
    /// The bytes the kernel read, which leave out the records that open each stream and those of a compound
    /// stream's header.
    pub bytes_read: u64,
}

#[derive(Debug)]
pub(crate) struct Package {
    pub(crate) header: Option<StreamHeader>,
    pub(crate) index: HashMap<u64, (usize, String)>,
    pub(crate) sendfs: String,
    pub(crate) sendsnap: Option<String>,
}

impl Package {
    pub(crate) fn find(&self, guid: u64) -> Option<(&StreamFs, &str)> {
        let header = self.header.as_ref()?;
        let (at, snapshot) = self.index.get(&guid)?;
        Some((&header.fss[*at], snapshot.as_str()))
    }

    fn recursive(&self) -> bool {
        self.header.as_ref().is_some_and(|header| header.recursive)
    }
}

pub(crate) fn owned_index(fss: &[StreamFs]) -> HashMap<u64, (usize, String)> {
    by_snapshot_guid(fss)
        .into_iter()
        .map(|(guid, (at, snapshot))| (guid, (at, snapshot.to_owned())))
        .collect()
}

pub(crate) struct Receive<'z, 'a> {
    pub(crate) zfs: &'z Zfs,
    pub(crate) args: &'a ReceiveArgs<'a>,
    pub(crate) input: File,
    pub(crate) holds: bool,
    pub(crate) top: Option<String>,
    pub(crate) domount: bool,
    pub(crate) summary: ReceiveSummary,
}

pub(super) struct Received {
    summary: ReceiveSummary,
    mount: Option<String>,
}

impl Received {
    pub(super) fn finish(mut self, zfs: &Zfs, line: Option<String>) -> Result<ReceiveSummary, Error> {
        let logged = match (line, self.summary.received.is_empty()) {
            (Some(line), false) => zfs.log(|| line),
            _ => Ok(()),
        };
        if let Some(top) = &self.mount
            && zfs.kind_if_any(top)? == Some(ZfsType::Filesystem)
        {
            let list = zfs.changelist(top, true)?.mounted_always();
            let failed = zfs.remount_each(&list, false);
            self.summary.not_mounted.extend(failed);
        }
        logged.map(|()| self.summary)
    }
}

pub(super) fn receive_line(args: &ReceiveArgs<'_>) -> String {
    let force = if args.force { " -F" } else { "" };
    let resumable = if args.resumable { " -s" } else { "" };
    let overrides = if args.overrides() || args.origin.is_some() {
        " (with -o property overrides)"
    } else {
        ""
    };
    format!("zfs receive{force}{resumable} {}{overrides}", args.target)
}

pub(crate) fn replication(resource: &str, reason: ReplicationError) -> Error {
    Error::Replication {
        resource: resource.to_owned(),
        reason,
    }
}

impl Zfs {
    /// Receives a send stream as `zfs receive` does (`zfs_receive`, `lib/libzfs/libzfs_sendrecv.c`): one
    /// snapshot's stream into a snapshot (`ZFS_IOC_RECV_NEW`), or a compound stream's streams into the snapshots of
    /// the filesystems and volumes its header lists, with the properties it carries set as received. For a
    /// compound stream of an incremental replication, the filesystems and snapshots that the sender renamed are
    /// renamed alike first, and with [`ReceiveArgs::force`] those it destroyed are destroyed, which is tried again
    /// once the streams are received; and for a raw one, the filesystems and volumes that are encryption roots in
    /// the header are made encryption roots, and the others inherit their keys.
    ///
    /// A snapshot that the target has already, under the GUID sent, is read past, as `zfs receive` skips it. Once
    /// all of it is received, the call logs `zfs receive <target>` to the pool's history, with `-F` before the
    /// target when forced, `-s` before it when resumable, and ` (with -o property overrides)` after it when
    /// [`ReceiveArgs::set`], [`ReceiveArgs::exclude`], [`ReceiveArgs::origin`] or [`ReceiveArgs::encryption`] were
    /// given, as truenas_pylibzfs words its receive, and mounts the top filesystem received and those beneath it
    /// that take its mount point.
    ///
    /// The call reads the record that opens each stream itself, and the kernel reads the rest. For a stream whose
    /// opening record carries a payload, as a raw or resumed stream's does, the kernel reads the payload and the
    /// record after it before it checks the snapshot, which leaves libzfs's skip of an existing snapshot reading
    /// the stream out of step; the call skips such a snapshot only when it exists under the name to receive, and
    /// checks that before the kernel reads anything.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] for a target or origin whose name is not one, [`Error::PropertyRefused`] for
    /// properties that cannot be set or excluded for the stream, and [`Error::Replication`] with
    /// [`ReplicationError::NoOrigin`] for an origin that does not exist or [`ReplicationError::OriginForCompound`]
    /// for an origin given with a compound stream, before anything is received. [`Error::Replication`] with
    /// [`ReplicationError::BadStream`] for a stream that cannot be received, [`ReplicationError::Io`] when it
    /// cannot be read, and the [`ReplicationError`] that `zfs receive` reports in its words for the destination and
    /// the kernel's refusals, such as [`ReplicationError::NeedsForce`], [`ReplicationError::SourceMismatch`],
    /// [`ReplicationError::Modified`], [`ReplicationError::Incomplete`] and [`ReplicationError::Interrupted`]. The
    /// first stream of a compound stream that fails ends the receive, leaving the streams before it received.
    /// [`ReplicationError::Untidy`] when the streams were received but what the header asks to rename, destroy or
    /// promote could not all be, in which case nothing is mounted. [`Error::Unmount`] when a filesystem that a full
    /// stream replaces cannot be unmounted. [`Error::Ioctl`] for what else the kernel refuses, as `EPERM` without the
    /// permission. [`Error::HistoryNotLogged`] when all of it was received but the line could not be logged.
    pub fn receive(&self, args: &ReceiveArgs<'_>) -> Result<ReceiveSummary, Error> {
        self.check_receive(args.target, args.origin)?;
        self.receive_stream(args)?.finish(self, Some(receive_line(args)))
    }

    pub(super) fn check_receive(&self, target: &str, origin: Option<&str>) -> Result<(), Error> {
        let types = ZfsTypes::FILESYSTEM.union(ZfsTypes::VOLUME).union(ZfsTypes::SNAPSHOT);
        check_name(target, types, true)?;
        if let Some(origin) = origin {
            check_name(origin, ZfsTypes::SNAPSHOT, false)?;
            if self.kind_if_any(origin)?.is_none() {
                return Err(replication(target, ReplicationError::NoOrigin(origin.to_owned())));
            }
        }
        Ok(())
    }

    /// Receives the stream as [`Zfs::receive`] does once [`Zfs::check_receive`] has passed, with the descriptor it
    /// read the stream through closed.
    pub(super) fn receive_stream(&self, args: &ReceiveArgs<'_>) -> Result<Received, Error> {
        let target = args.target;
        let input = args
            .input
            .try_clone_to_owned()
            .map_err(|e| replication(target, ReplicationError::Io(e)))?;
        let mut run = Receive {
            zfs: self,
            args,
            input: File::from(input),
            holds: false,
            top: None,
            domount: false,
            summary: ReceiveSummary::default(),
        };
        let first = match read_begin(&mut run.input) {
            Ok(Some(first)) => first,
            Ok(None) => {
                return Err(replication(
                    target,
                    ReplicationError::BadStream(StreamError::NothingToReceive),
                ));
            }
            Err(e) => return Err(replication(target, e)),
        };
        run.holds |= first.begin.features.contains(StreamFeatures::HOLDS);
        match first.begin.header_type {
            COMPOUNDSTREAM if args.origin.is_some() => {
                return Err(replication(target, ReplicationError::OriginForCompound));
            }
            COMPOUNDSTREAM => run.package(first)?,
            _ => run.receive_one(first, None, args.origin)?,
        }
        Ok(Received {
            mount: (args.mount && run.domount).then(|| run.top.clone()).flatten(),
            summary: run.summary,
        })
    }

    /// Discards the partial state of a resumable receive into `resource`, as `zfs receive -A` does
    /// (`zfs_do_receive`, `cmd/zfs/zfs_main.c`): it destroys the hidden `<resource>/%recv` that a receive into an
    /// existing filesystem or volume left, or else `resource` itself, which a receive left inconsistent with a
    /// `receive_resume_token`. Nothing is unmounted, since neither is mounted. When `resource` is the one destroyed,
    /// its mount point is removed where `remove_mountpoint` (`lib/libzfs/libzfs_mount.c`) removes it. So a
    /// `mountpoint` that the stream or a local value set is left, and so is a directory that is not empty or has the
    /// `IMMUTABLE` attribute. It logs `zfs receive -A <resource>` to the pool's history.
    ///
    /// # Errors
    ///
    /// [`Error::ResourceRefused`] for a name that cannot be a filesystem's or volume's. [`Error::Replication`] with
    /// [`ReplicationError::NoResumableState`] when there is no partial state to discard. [`Error::Ioctl`] for what
    /// the kernel refuses, as `ENOENT` when `resource` does not exist and `EPERM` without the permission.
    /// [`Error::HistoryNotLogged`] when the state was discarded but the line could not be logged.
    pub fn abort_resumable_receive(&self, resource: &str) -> Result<(), Error> {
        let types = ZfsTypes::FILESYSTEM.union(ZfsTypes::VOLUME);
        check_name(resource, types, false)?;
        let partial = format!("{resource}/%recv");
        let hidden = partial.len() < ZFS_MAX_DATASET_NAME_LEN
            && matches!(self.kind_if_any(&partial)?, Some(ZfsType::Filesystem | ZfsType::Volume));
        let (doomed, point) = match hidden {
            true => (partial.as_str(), None),
            false => {
                let found = self.device().objset_stats(&ObjsetStatsArgs {
                    name: resource,
                    want: ObjsetMask::PROPS,
                })?;
                let token = found
                    .props
                    .as_ref()
                    .is_some_and(|props| props.contains(ZfsProp::ReceiveResumeToken.name()));
                if !found.stats.inconsistent || !token {
                    return Err(replication(
                        resource,
                        ReplicationError::NoResumableState(resource.to_owned()),
                    ));
                }
                let (altroot, _) = self.mount_pool(resource)?;
                let point = crate::resource::mount::removable_mount_point(
                    resource,
                    &found.stats,
                    found.props.as_ref(),
                    altroot.as_deref(),
                )?;
                (resource, point)
            }
        };
        match self.device().destroy(&truenas_zfs_ioctl::DestroyArgs {
            name: doomed,
            defer: false,
        }) {
            Err(e) if e.errno() != Some(Errno::ENOENT) => return Err(e.into()),
            _ => {}
        }
        if let Some(point) = point {
            crate::resource::mount::remove_mount_point(&point, false);
        }
        self.log(|| format!("zfs receive -A {resource}"))
    }
}

impl Receive<'_, '_> {
    /// Receives a compound stream after its begin record, as `zfs_receive_package` does.
    fn package(&mut self, first: ReadBegin) -> Result<(), Error> {
        let target = self.args.target;
        let (header, checksum) = read_compound_header(&mut self.input, &first).map_err(|e| replication(target, e))?;
        let recursive = header.as_ref().is_some_and(|header| header.recursive);
        if recursive && target.contains('@') {
            return Err(replication(target, ReplicationError::SnapshotForMany));
        }
        read_header_end(&mut self.input, first.swapped, checksum).map_err(|e| replication(target, e))?;
        let (sendfs, sendsnap) = match first.begin.to_name.split_once('@') {
            Some((fs, snap)) => (fs.to_owned(), Some(snap.to_owned())),
            None => (first.begin.to_name.clone(), None),
        };
        let package = Package {
            index: header
                .as_ref()
                .map(|header| owned_index(&header.fss))
                .unwrap_or_default(),
            header,
            sendfs,
            sendsnap,
        };
        let replicating = package
            .header
            .as_ref()
            .is_some_and(|header| header.recursive && header.from.is_some());
        if replicating {
            let mut renamed = Vec::new();
            let _ = self.tidy(target, &package, self.args.mount.then_some(&mut renamed));
            self.unmount_renamed(&renamed);
        }
        let mut received = Ok(());
        loop {
            let next = match read_begin(&mut self.input) {
                Ok(Some(next)) => next,
                Ok(None) => break,
                Err(e) => {
                    received = Err(replication(target, e));
                    break;
                }
            };
            self.holds |= next.begin.features.contains(StreamFeatures::HOLDS);
            if next.begin.header_type == COMPOUNDSTREAM {
                received = Err(replication(
                    target,
                    ReplicationError::BadStream(StreamError::NestedCompound),
                ));
                break;
            }
            if let Err(e) = self.receive_one(next, Some(&package), None) {
                received = Err(e);
                break;
            }
        }
        let mut untidy = Vec::new();
        if replicating {
            untidy.extend(self.tidy(target, &package, None));
        }
        let raw = package.header.as_ref().is_some_and(|header| header.raw);
        if let (true, Some(top)) = (raw, self.top.clone()) {
            untidy.extend(self.fix_encryption_hierarchy(&top, &package));
        }
        received?;
        if !untidy.is_empty() {
            self.domount = false;
            return Err(replication(target, ReplicationError::Untidy(untidy)));
        }
        Ok(())
    }

    fn unmount_renamed(&self, renamed: &[String]) {
        for name in renamed {
            if self.zfs.kind_if_any(name).ok().flatten() != Some(ZfsType::Filesystem) {
                continue;
            }
            if let Ok(list) = self.zfs.changelist(name, true) {
                let _ = self
                    .zfs
                    .unmount_changelist(&list, truenas_ros::mount::MntFlags::UMOUNT_NOFOLLOW);
            }
        }
    }
}

#[cfg(test)]
mod tests;
