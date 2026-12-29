// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::AsFd;

use truenas_nvpair::{NvList, NvValue};
use truenas_ros::mount::MntFlags;
use truenas_zfs_ioctl::{
    DatasetListArgs, Errno, Error as IoctlError, HoldArgs, Objset, ObjsetMask, ObjsetStatsArgs, ObjsetType, RecvArgs,
    SetPropsArgs, SnapshotListArgs, WrappingKey,
};

use super::{Package, PropertyNotReceived, Receive, replication};
use crate::error::Error;
use crate::props::ZfsProp;
use crate::props::ZfsTypes;
use crate::props::prop_string;
use crate::props::set::{Changes, NewValue, PropertyRefusal, is_receivable_name, refused};
use crate::replication::error::{ReplicationError, StreamError};
use crate::replication::stream::{DRR_FLAG_CLONE, ReadBegin, StreamFeatures, discard, skip_stream};
use crate::resource::encryption::{
    NewEncryption, NewKey, NewKeySource, ZIO_CRYPT_OFF, ZIO_CRYPT_ON, encrypted_in, is_off, new_key,
};
use crate::resource::name::check_new_name;
use crate::resource::set::applies;
use crate::resource::{DMU_OST_ZFS, DMU_OST_ZVOL, ZfsType};
use crate::snapshot::holds::MAX_TAG;

const ZPROP_ERR_NOCLEAR: u64 = 1;

struct Destination {
    destsnap: String,
    name: String,
    exists: bool,
    newfs: bool,
    wantsnewfs: bool,
    hastoken: bool,
    origprops: Option<NvList>,
    origin: Option<String>,
}

impl Receive<'_, '_> {
    /// Receives one snapshot's stream after its begin record, as `zfs_receive_one` does.
    pub(super) fn receive_one(
        &mut self,
        sub: ReadBegin,
        package: Option<&Package>,
        origin: Option<&str>,
    ) -> Result<(), Error> {
        let begin = &sub.begin;
        let target = self.args.target;
        let recursive = package.is_some_and(Package::recursive);
        let sendfs = package.map_or_else(|| begin.to_fs(), |package| package.sendfs.as_str());
        let found = package.and_then(|package| package.find(begin.to_guid));
        let parent_snapguid = found.map_or(0, |(fs, _)| fs.parent_from);
        let snapname = found.map(|(_, snapshot)| snapshot);
        let mut rcvprops = found.and_then(|(fs, _)| fs.props.clone());
        if let Some(props) = &mut rcvprops {
            props.remove(ZfsProp::Keylocation.name());
        }
        let unstored = take_unreceivable(rcvprops.as_mut());
        let mut snapprops = found.and_then(|(fs, snapshot)| fs.snapprops(snapshot)).cloned();
        let unstored_snapprops = take_unreceivable(snapprops.as_mut());
        let snapholds = match (self.holds, found) {
            (true, Some((fs, snapshot))) => match fs.snapholds.as_ref().and_then(|holds| holds.get(snapshot)) {
                Some(NvValue::Nvlist(tags)) => tags
                    .iter()
                    .filter_map(|tag| tag.name_str())
                    .filter(|tag| !tag.is_empty() && tag.len() < MAX_TAG)
                    .map(str::to_owned)
                    .collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let chopprefix = match target.contains('@') {
            true => "",
            false => match begin.to_name.strip_prefix(sendfs) {
                Some(rest) if rest.is_empty() || rest.starts_with(['/', '@']) => rest,
                _ => {
                    return Err(replication(
                        target,
                        ReplicationError::BadStream(StreamError::OutsideSent(begin.to_name.clone())),
                    ));
                }
            },
        };
        let destsnap = format!("{target}{chopprefix}");
        check_new_name(&destsnap, ZfsTypes::SNAPSHOT)?;
        let clone = begin.flags & DRR_FLAG_CLONE != 0;
        let origin_given = origin.is_some();
        let origin = match origin {
            Some(origin) => Some(origin.to_owned()),
            None if clone => match self.zfs.guid_to_name(&destsnap, begin.from_guid)? {
                Some(found) => Some(found),
                None => {
                    return Err(replication(
                        &destsnap,
                        ReplicationError::NoCloneOrigin(destsnap.clone()),
                    ));
                }
            },
            None => None,
        };
        let features = begin.features;
        let resuming = features.contains(StreamFeatures::RESUMING);
        let raw = features.contains(StreamFeatures::RAW);
        let new_stream = begin.from_guid == 0 || clone || origin_given;
        let wantsnewfs = new_stream && !resuming;
        let resumingnewfs = new_stream && resuming;
        let destsnap = self.located(
            destsnap,
            wantsnewfs,
            parent_snapguid,
            begin.from_guid,
            &begin.to_name,
            sendfs,
        )?;
        let name = destsnap
            .split_once('@')
            .map_or(destsnap.as_str(), |(fs, _)| fs)
            .to_owned();
        let existing = self.zfs.objset_if_any(&name, ObjsetMask::PROPS)?;
        let fail = |reason| Err(replication(&destsnap, reason));
        let mut dest = Destination {
            destsnap: destsnap.clone(),
            name: name.clone(),
            exists: existing.is_some(),
            newfs: false,
            wantsnewfs,
            hastoken: false,
            origprops: None,
            origin,
        };
        let mut clp = None;
        match existing {
            Some(objset) => {
                self.check_existing(&objset, &dest, begin.objset_type, raw, resumingnewfs)?;
                if objset.stats.objset_type == ObjsetType::Filesystem && (wantsnewfs || resumingnewfs) {
                    let list = self.zfs.name_changelist(&name)?;
                    self.zfs.unmount_changelist(&list, MntFlags::UMOUNT_NOFOLLOW)?;
                    clp = Some(list);
                }
                dest.newfs = resuming && objset.stats.inconsistent;
                dest.origprops = objset.props;
                dest.hastoken = dest
                    .origprops
                    .as_ref()
                    .is_some_and(|props| props.contains(ZfsProp::ReceiveResumeToken.name()));
            }
            None => {
                let Some((parent, _)) = name.rsplit_once('/').filter(|_| wantsnewfs) else {
                    return fail(ReplicationError::NoDestination(name.clone()));
                };
                match self.zfs.kind_if_any(parent)? {
                    None => return fail(ReplicationError::NoParent(parent.to_owned())),
                    Some(ZfsType::Filesystem) => {}
                    Some(_) => return fail(ReplicationError::ParentNotFilesystem(parent.to_owned())),
                }
                dest.newfs = true;
            }
        }
        let toplevel = match &self.top {
            None => {
                self.top = Some(name.clone());
                true
            }
            Some(top) => *top == name,
        };
        let received = self.receive_into(
            &sub,
            &dest,
            package,
            ReceiveInto {
                recursive,
                toplevel,
                rcvprops,
                unstored,
                snapprops,
                unstored_snapprops,
                snapholds,
                snapname,
            },
        );
        if let Some(list) = &clp
            && self.args.mount
        {
            let failed = self.zfs.remount_each(list, false);
            self.summary.not_mounted.extend(failed);
        }
        let in_package = package.is_some_and(|package| package.header.is_some());
        let redacted = features.contains(StreamFeatures::REDACTED);
        if (dest.newfs || in_package) && begin.objset_type == DMU_OST_ZFS && !redacted {
            self.domount = true;
        }
        received
    }

    /// The snapshot to create once a missing parent or filesystem is looked for by the GUID the header or stream
    /// gives for it, as `zfs_receive_one` finds a filesystem that was renamed or moved.
    fn located(
        &self,
        destsnap: String,
        wantsnewfs: bool,
        parent_snapguid: u64,
        fromguid: u64,
        to_name: &str,
        sendfs: &str,
    ) -> Result<String, Error> {
        let fs_of = |name: &str| name.split_once('@').map_or(name, |(fs, _)| fs).to_owned();
        if wantsnewfs {
            let Some(at) = destsnap.rfind('/') else {
                return Ok(destsnap);
            };
            let parent = &destsnap[..at];
            if self.zfs.kind_if_any(parent)?.is_none()
                && let Some(found) = self.zfs.guid_to_name(parent, parent_snapguid)?
            {
                return Ok(format!("{}{}", fs_of(&found), &destsnap[at..]));
            }
            return Ok(destsnap);
        }
        let fs = fs_of(&destsnap);
        let rest = to_name.strip_prefix(sendfs).unwrap_or_default();
        if !rest.is_empty()
            && !rest.starts_with('@')
            && self.zfs.kind_if_any(&fs)?.is_none()
            && let Some(found) = self.zfs.guid_to_name(&fs, fromguid)?
        {
            let at = destsnap.find('@').unwrap_or(destsnap.len());
            return Ok(format!("{}{}", fs_of(&found), &destsnap[at..]));
        }
        Ok(destsnap)
    }

    fn check_existing(
        &self,
        objset: &Objset,
        dest: &Destination,
        objset_type: u32,
        raw: bool,
        resumingnewfs: bool,
    ) -> Result<(), Error> {
        let name = dest.name.as_str();
        let fail = |reason| Err(replication(&dest.destsnap, reason));
        if dest.wantsnewfs {
            if !self.args.force {
                return fail(ReplicationError::NeedsForce(name.to_owned()));
            }
            if let Some(snapshot) = self.first_snapshot(name)? {
                return fail(ReplicationError::HasSnapshots(snapshot));
            }
            let volume = objset_type == DMU_OST_ZVOL;
            if volume && !name.contains('/') {
                return fail(ReplicationError::VolumeOverRoot(name.to_owned()));
            }
            if volume && let Some(child) = self.first_child(name)? {
                return fail(ReplicationError::VolumeOverChildren(child));
            }
        }
        if resumingnewfs && !objset.stats.inconsistent && !self.args.force {
            return fail(ReplicationError::ResumeExists(name.to_owned()));
        }
        if dest.wantsnewfs && objset.stats.origin.is_some() {
            return fail(ReplicationError::IsClone(name.to_owned()));
        }
        let encrypted = objset.props.as_ref().is_some_and(encrypted_in);
        if !dest.wantsnewfs && !encrypted && raw {
            return fail(ReplicationError::RawOverUnencrypted(name.to_owned()));
        }
        if dest.wantsnewfs && self.args.force && (raw || encrypted) {
            return fail(ReplicationError::ForceOverEncrypted(name.to_owned()));
        }
        Ok(())
    }

    fn first_snapshot(&self, name: &str) -> Result<Option<String>, Error> {
        let mut list = self.zfs.device().snapshot_list(&SnapshotListArgs {
            dataset: name,
            want: ObjsetMask::empty(),
            min_txg: None,
            max_txg: None,
        })?;
        Ok(list.next().transpose()?.map(|snapshot| snapshot.name))
    }

    fn first_child(&self, name: &str) -> Result<Option<String>, Error> {
        let mut list = self.zfs.device().dataset_list(&DatasetListArgs {
            parent: name,
            want: ObjsetMask::empty(),
        })?;
        Ok(list.next().transpose()?.map(|child| child.name))
    }

    fn receive_into(
        &mut self,
        sub: &ReadBegin,
        dest: &Destination,
        package: Option<&Package>,
        mut one: ReceiveInto<'_>,
    ) -> Result<(), Error> {
        let begin = &sub.begin;
        let raw = begin.features.contains(StreamFeatures::RAW);
        let kind = match begin.objset_type {
            DMU_OST_ZFS => ZfsType::Filesystem,
            DMU_OST_ZVOL => ZfsType::Volume,
            other => {
                return Err(replication(
                    &dest.destsnap,
                    ReplicationError::BadStream(StreamError::BadObjsetType(other)),
                ));
            }
        };
        let (mut local, key) = self.cmdline_props(kind, dest, raw, &mut one)?;
        if dest.wantsnewfs && !raw && one.rcvprops.is_some() && !self.args.names_encryption() {
            local
                .get_or_insert_with(NvList::new)
                .add(ZfsProp::Encryption.name(), ZIO_CRYPT_OFF)
                .expect("a short name");
        }
        if begin.payload_len != 0
            && self
                .zfs
                .snapshot_stats(&dest.destsnap)?
                .is_some_and(|(guid, _)| guid == begin.to_guid)
        {
            discard(&mut self.input, u64::from(begin.payload_len)).map_err(|e| replication(&dest.destsnap, e))?;
            return self.skip(&dest.destsnap, sub.swapped);
        }
        let recv_name = match dest.exists {
            true => dest.name.as_str(),
            false => dest
                .name
                .rsplit_once('/')
                .map_or(dest.name.as_str(), |(parent, _)| parent),
        };
        let received = self.zfs.device().receive(&RecvArgs {
            name: recv_name,
            snapshot: &dest.destsnap,
            begin_record: &sub.raw,
            fd: self.input.as_fd(),
            props: one.rcvprops.as_ref(),
            local_props: local.as_ref(),
            origin: dest.origin.as_deref(),
            force: self.args.force,
            heal: false,
            resumable: self.args.resumable,
            key: key.as_ref(),
        });
        let outcome = match received {
            Ok(outcome) => outcome,
            Err(e) => {
                let absent = matches!(e.errno(), Some(Errno::ENOENT | Errno::EEXIST));
                if absent && begin.payload_len == 0 && self.has_snapshot_guid(&dest.name, begin.to_guid)? {
                    return self.skip(&dest.destsnap, sub.swapped);
                }
                return Err(self.receive_failure(e, dest, begin.features, local.as_ref()));
            }
        };
        self.summary.bytes_read += outcome.read_bytes;
        let last = package.and_then(|package| package.sendsnap.as_deref());
        for (property, errno) in outcome.failed_props {
            if one.snapname.is_none() || last.is_none() || last == one.snapname || property != "refquota" {
                self.summary.property_errors.push(PropertyNotReceived {
                    resource: dest.name.clone(),
                    property,
                    errno,
                });
            }
        }
        let unstored = one.unstored.drain(..).map(|property| (dest.name.clone(), property));
        let unstored_snapprops = one
            .unstored_snapprops
            .drain(..)
            .map(|property| (dest.destsnap.clone(), property));
        for (resource, property) in unstored.chain(unstored_snapprops) {
            self.summary.property_errors.push(PropertyNotReceived {
                resource,
                property,
                errno: Errno::ENAMETOOLONG,
            });
        }
        if let Some(props) = &one.snapprops {
            let _ = self.zfs.device().set_props(&SetPropsArgs {
                name: &dest.destsnap,
                props,
                received: true,
            });
        }
        for tag in &one.snapholds {
            let _ = self.zfs.device().hold(&HoldArgs {
                holds: &[(dest.destsnap.as_str(), tag.as_str())],
                cleanup: None,
            });
        }
        if outcome.error_flags & ZPROP_ERR_NOCLEAR != 0 {
            self.summary.not_cleared.push(dest.name.clone());
        }
        self.summary.received.push(dest.destsnap.clone());
        Ok(())
    }

    fn skip(&mut self, destsnap: &str, swapped: bool) -> Result<(), Error> {
        skip_stream(&mut self.input, swapped).map_err(|e| replication(destsnap, e))?;
        self.summary.skipped.push(destsnap.to_owned());
        Ok(())
    }

    fn has_snapshot_guid(&self, name: &str, guid: u64) -> Result<bool, Error> {
        let list = match self.zfs.device().snapshot_list(&SnapshotListArgs {
            dataset: name,
            want: ObjsetMask::empty(),
            min_txg: None,
            max_txg: None,
        }) {
            Ok(list) => list,
            Err(e) if matches!(e.errno(), Some(Errno::ENOENT | Errno::ESRCH)) => return Ok(false),
            Err(e) => return Err(e.into()),
        };
        for snapshot in list {
            match snapshot {
                Ok(snapshot) if snapshot.stats.guid == guid => return Ok(true),
                Ok(_) => {}
                Err(e) if matches!(e.errno(), Some(Errno::ENOENT | Errno::ESRCH)) => return Ok(false),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(false)
    }

    fn embeds_into_encrypted(&self, dest: &Destination, features: StreamFeatures, local: Option<&NvList>) -> bool {
        let plain = !features.contains(StreamFeatures::RAW) && !features.contains(StreamFeatures::RESUMING);
        if !plain || !features.contains(StreamFeatures::EMBED_DATA) {
            return false;
        }
        let encrypted = |name: &str| self.zfs.encrypted(name).unwrap_or(false);
        let cipher = ZfsProp::Encryption.name();
        match &dest.origin {
            Some(_) if dest.exists => false,
            Some(origin) => encrypted(origin),
            None if dest.wantsnewfs => match local.and_then(|props| props.lookup::<u64>(cipher).ok()) {
                Some(crypt) => crypt != ZIO_CRYPT_OFF,
                None => dest.name.rsplit_once('/').is_some_and(|(parent, _)| encrypted(parent)),
            },
            None => dest.origprops.as_ref().is_some_and(encrypted_in),
        }
    }

    /// What a failed receive is reported as, in the words `zfs_receive_one` has for each error.
    fn receive_failure(
        &self,
        e: IoctlError,
        dest: &Destination,
        features: StreamFeatures,
        local: Option<&NvList>,
    ) -> Error {
        let raw = features.contains(StreamFeatures::RAW);
        let name = dest.name.clone();
        let created = || match dest.newfs {
            true => dest.name.clone(),
            false => dest.destsnap.clone(),
        };
        let reason = match e.errno() {
            Some(Errno::ENODEV) => ReplicationError::SourceMismatch(name),
            Some(Errno::ETXTBSY) => ReplicationError::Modified(name),
            Some(Errno::EACCES) if raw && dest.wantsnewfs => ReplicationError::NewKeyFailed(name),
            Some(Errno::EACCES) if raw => ReplicationError::KeyMismatch(name),
            Some(Errno::EACCES) => ReplicationError::KeyNotLoaded(name),
            Some(Errno::EEXIST) => ReplicationError::Exists(created()),
            Some(Errno::EINVAL) if self.embeds_into_encrypted(dest, features, local) => {
                ReplicationError::EmbeddedIntoEncrypted(name)
            }
            Some(errno @ (Errno::ECKSUM | Errno::ZFS_ERR_STREAM_TRUNCATED)) => ReplicationError::Incomplete {
                snapshot: dest.destsnap.clone(),
                checksum: errno == Errno::ECKSUM,
                resume_token: self.args.resumable.then(|| self.resume_token(&name)).flatten(),
            },
            Some(Errno::ZFS_ERR_STREAM_LARGE_BLOCK_MISMATCH) => ReplicationError::LargeBlockMismatch,
            Some(Errno::ENOTSUP) => ReplicationError::PoolNeedsUpgrade,
            Some(Errno::ZFS_ERR_CRYPTO_NOTSUP) => ReplicationError::CryptoNotSupported,
            Some(Errno::EDQUOT) => ReplicationError::QuotaExceeded(name),
            Some(Errno::ZFS_ERR_FROM_IVSET_GUID_MISSING) => ReplicationError::IvsetGuidMissing,
            Some(Errno::ZFS_ERR_FROM_IVSET_GUID_MISMATCH) => ReplicationError::IvsetGuidMismatch,
            Some(Errno::ZFS_ERR_SPILL_BLOCK_FLAG_MISSING) => ReplicationError::SpillBlockFlagMissing,
            Some(Errno::ZFS_ERR_RESUME_EXISTS) => ReplicationError::ResumeExists(created()),
            Some(Errno::EBUSY) if dest.hastoken => ReplicationError::PartiallyComplete(name),
            Some(Errno::EINTR) => ReplicationError::Interrupted,
            _ => return e.into(),
        };
        replication(&dest.destsnap, reason)
    }

    fn resume_token(&self, name: &str) -> Option<String> {
        let found = self
            .zfs
            .device()
            .objset_stats(&ObjsetStatsArgs {
                name,
                want: ObjsetMask::PROPS,
            })
            .ok()?;
        prop_string(&found.props?, ZfsProp::ReceiveResumeToken.name()).map(str::to_owned)
    }

    /// The properties that the arguments set and exclude, with the wrapping key of a new encryption root, as
    /// `zfs_setup_cmdline_props` works them out.
    fn cmdline_props(
        &self,
        kind: ZfsType,
        dest: &Destination,
        raw: bool,
        one: &mut ReceiveInto<'_>,
    ) -> Result<(Option<NvList>, Option<WrappingKey>), Error> {
        let args = self.args;
        if !args.overrides() {
            return Ok((None, None));
        }
        let (newfs, recursive) = (dest.wantsnewfs, one.recursive);
        let crypto = |prop: Option<ZfsProp>| {
            matches!(
                prop,
                Some(ZfsProp::Encryption | ZfsProp::Keyformat | ZfsProp::Pbkdf2Iters)
            )
        };
        let mut local = NvList::new();
        for excluded in &args.excluded {
            let prop = ZfsProp::from_name(excluded);
            if crypto(prop) {
                if raw {
                    return Err(refused(excluded, PropertyRefusal::NotForRaw));
                }
                if !newfs && recursive {
                    continue;
                }
            }
            if applies(excluded, kind).is_err() {
                continue;
            }
            let source = dest.origprops.as_ref().and_then(|props| match props.get(excluded) {
                Some(NvValue::Nvlist(entry)) => entry.lookup::<&str>("source").ok(),
                _ => None,
            });
            if source == Some(dest.name.as_str()) {
                continue;
            }
            let inheritable = prop.is_none_or(|prop| prop.desc().inheritable());
            match &mut one.rcvprops {
                Some(props) if !inheritable && props.contains(excluded) => {
                    props.remove(excluded);
                }
                _ => local.add(excluded, NvValue::Boolean).expect("a property name"),
            }
        }
        let mut oprops = Changes::default();
        for (name, value) in args.changes.iter() {
            let prop = ZfsProp::from_name(name);
            if crypto(prop) {
                if raw {
                    return Err(refused(name, PropertyRefusal::NotForRaw));
                }
                if !newfs && recursive {
                    continue;
                }
                if !newfs {
                    return Err(refused(name, PropertyRefusal::NotForIncremental));
                }
            }
            if applies(name, kind).is_err() {
                if recursive {
                    continue;
                }
                return Err(refused(name, PropertyRefusal::NotFor(kind)));
            }
            oprops.put(name, value.clone());
        }
        let cipher = ZfsProp::Encryption.name();
        let mut with_key = None;
        if let Some(encryption) = &args.encryption {
            if raw {
                return Err(refused(cipher, PropertyRefusal::NotForRaw));
            }
            if newfs || !recursive {
                if !newfs {
                    return Err(refused(cipher, PropertyRefusal::NotForIncremental));
                }
                with_key = Some(encryption);
            }
        }
        if !one.toplevel {
            for name in oprops.names() {
                local.add(name, NvValue::Boolean).expect("a property name");
            }
            if let Some(encryption) = with_key {
                let mut names = vec![cipher, ZfsProp::Keyformat.name(), ZfsProp::Keylocation.name()];
                if encryption.format == crate::KeyFormat::Passphrase {
                    names.push(ZfsProp::Pbkdf2Iters.name());
                }
                for name in names {
                    local.add(name, NvValue::Boolean).expect("a property name");
                }
            }
            return Ok(((!local.is_empty()).then_some(local), None));
        }
        let location = ZfsProp::Keylocation.name();
        if dest.exists {
            let setonce = oprops
                .names()
                .find(|name| ZfsProp::from_name(name).is_some_and(|prop| prop.desc().setonce()));
            if let Some(name) = setonce {
                return Err(refused(name, PropertyRefusal::CreationOnly));
            }
            if with_key.is_some() {
                return Err(refused(ZfsProp::Keyformat.name(), PropertyRefusal::CreationOnly));
            }
            if let Some(NewValue::Text(wanted)) = oprops.get(location) {
                let encrypted = dest.origprops.as_ref().is_some_and(encrypted_in);
                let rule = match (encrypted, wanted.as_str()) {
                    (false, wanted) if wanted != "none" => Some("must be none for a resource that is not encrypted"),
                    (true, "none") => Some("cannot be none for an encrypted resource"),
                    _ => None,
                };
                if let Some(rule) = rule {
                    return Err(refused(location, PropertyRefusal::BadValue(rule)));
                }
            }
        }
        if with_key.is_some() && oprops.get(location).is_some() {
            return Err(refused(location, PropertyRefusal::GivenByArgs));
        }
        let mut key = None;
        if !raw && (newfs || !recursive) {
            let parent = dest
                .name
                .rsplit_once('/')
                .map_or(dest.name.as_str(), |(parent, _)| parent);
            key = self.receive_crypto(parent, &dest.name, &oprops, with_key)?;
        }
        for (name, value) in oprops.iter() {
            match value {
                NewValue::Number(n) => local.add(name, *n),
                NewValue::Text(text) => local.add(name, NvValue::String(cstring(name, text)?)),
            }
            .expect("a property name");
        }
        let Some(new) = key else {
            return Ok(((!local.is_empty()).then_some(local), None));
        };
        if oprops.get(cipher).is_none() {
            let NewValue::Number(on) = NewValue::Number(ZIO_CRYPT_ON) else {
                unreachable!("an index value")
            };
            local.add(cipher, on).expect("a short name");
        }
        for pair in new.props.iter() {
            local
                .add(pair.name_str().expect("a property name"), pair.value().clone())
                .expect("a property name");
        }
        Ok((Some(local), Some(new.key)))
    }

    /// The checks of `zfs_crypto_create` on the encryption the arguments give a new filesystem or volume beneath
    /// `parent`.
    fn receive_crypto<'k>(
        &self,
        parent: &str,
        name: &str,
        oprops: &Changes,
        with_key: Option<&NewEncryption<'k>>,
    ) -> Result<Option<NewKey<'k>>, Error> {
        let cipher_name = ZfsProp::Encryption.name();
        let implied = NewValue::Number(ZIO_CRYPT_ON);
        let cipher = oprops.get(cipher_name).or(with_key.map(|_| &implied));
        let location = match with_key {
            Some(encryption) => Some(match encryption.key {
                NewKeySource::Key(_) => "prompt",
                NewKeySource::Location(location) => location,
            }),
            None => match oprops.get(ZfsProp::Keylocation.name()) {
                Some(NewValue::Text(location)) => Some(location.as_str()),
                _ => None,
            },
        };
        let parent_encrypted = self.zfs.encrypted(parent)?;
        let encrypted = match cipher {
            Some(cipher) => !is_off(cipher),
            None => parent_encrypted,
        };
        if !encrypted {
            if with_key.is_some() || location.is_some_and(|location| location != "none") {
                return Err(refused(
                    cipher_name,
                    PropertyRefusal::BadValue("must be on for a key of its own"),
                ));
            }
            return Ok(None);
        }
        if !parent_encrypted && location.is_none() && with_key.is_none() {
            return Err(refused(
                cipher_name,
                PropertyRefusal::BadValue("needs a key of its own, since nothing above it is encrypted"),
            ));
        }
        if location.is_some() && with_key.is_none() {
            return Err(refused(
                ZfsProp::Keylocation.name(),
                PropertyRefusal::BadValue("needs a key format, which only a new encryption root takes"),
            ));
        }
        with_key.map(|encryption| new_key(name, encryption)).transpose()
    }
}

fn cstring(name: &str, text: &str) -> Result<std::ffi::CString, Error> {
    std::ffi::CString::new(text).map_err(|_| refused(name, PropertyRefusal::BadValue("holds a NUL byte")))
}

fn take_unreceivable(props: Option<&mut NvList>) -> Vec<String> {
    let Some(props) = props else {
        return Vec::new();
    };
    let names: Vec<String> = props
        .iter()
        .filter_map(|pair| pair.name_str())
        .filter(|name| !is_receivable_name(name))
        .map(str::to_owned)
        .collect();
    for name in &names {
        props.remove(name);
    }
    names
}

pub(super) struct ReceiveInto<'p> {
    recursive: bool,
    toplevel: bool,
    rcvprops: Option<NvList>,
    unstored: Vec<String>,
    snapprops: Option<NvList>,
    unstored_snapprops: Vec<String>,
    snapholds: Vec<String>,
    snapname: Option<&'p str>,
}
