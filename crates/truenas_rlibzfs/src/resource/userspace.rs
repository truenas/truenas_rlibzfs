// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::thread;
use std::time::Duration;
use std::vec;

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::{Errno, SetPropsArgs, UserspaceArgs, UserspaceOneArgs};

use super::encryption::ZFS_KEYSTATUS_UNAVAILABLE;
use crate::error::Error;
use crate::props::set::refused;
use crate::props::{PropertyRefusal, ZfsProp, ZfsPropSet};
use crate::resource::{ResourceArgs, ResourceRefusal, ZfsType, resource_refused};
use crate::zfs::Zfs;

/// How often a read of user accounting is tried while the filesystem is being unmounted, and how long it waits
/// between tries, as truenas_pylibzfs tries (`py_iter_userspace`, `src/libzfs/py_zfs_iter.c`).
const BUSY_TRIES: u32 = 50;
const BUSY_WAIT: Duration = if cfg!(test) {
    Duration::ZERO
} else {
    Duration::from_millis(100)
};

fn while_busy<T>(read: impl Fn() -> Result<T, truenas_zfs_ioctl::Error>) -> Result<T, truenas_zfs_ioctl::Error> {
    for _ in 1..BUSY_TRIES {
        match read() {
            Err(truenas_zfs_ioctl::Error::Failed {
                errno: Errno::EBUSY, ..
            }) => thread::sleep(BUSY_WAIT),
            result => return result,
        }
    }
    read()
}

/// A figure of user accounting, named as truenas_pylibzfs names it (`ZFSUserQuota`), in the order of
/// `zfs_userquota_prop_t` (`include/sys/fs/zfs.h`). The `Used` figures are what a user, group or project uses,
/// and the `Quota` figures the most it may use, in bytes or, for the `Obj` figures, in objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ZfsUserQuota {
    /// `userused@`
    UserUsed,
    /// `userquota@`
    UserQuota,
    /// `groupused@`
    GroupUsed,
    /// `groupquota@`
    GroupQuota,
    /// `userobjused@`
    UserObjUsed,
    /// `userobjquota@`
    UserObjQuota,
    /// `groupobjused@`
    GroupObjUsed,
    /// `groupobjquota@`
    GroupObjQuota,
    /// `projectused@`
    ProjectUsed,
    /// `projectquota@`
    ProjectQuota,
    /// `projectobjused@`
    ProjectObjUsed,
    /// `projectobjquota@`
    ProjectObjQuota,
}

impl ZfsUserQuota {
    /// Every figure, in the kernel's order.
    pub const ALL: [Self; 12] = [
        Self::UserUsed,
        Self::UserQuota,
        Self::GroupUsed,
        Self::GroupQuota,
        Self::UserObjUsed,
        Self::UserObjQuota,
        Self::GroupObjUsed,
        Self::GroupObjQuota,
        Self::ProjectUsed,
        Self::ProjectQuota,
        Self::ProjectObjUsed,
        Self::ProjectObjQuota,
    ];

    /// The start of the names of its properties, such as `userquota@` in `userquota@1000`
    /// (`zfs_userquota_prop_prefixes`, `module/zcommon/zfs_prop.c`).
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::UserUsed => "userused@",
            Self::UserQuota => "userquota@",
            Self::GroupUsed => "groupused@",
            Self::GroupQuota => "groupquota@",
            Self::UserObjUsed => "userobjused@",
            Self::UserObjQuota => "userobjquota@",
            Self::GroupObjUsed => "groupobjused@",
            Self::GroupObjQuota => "groupobjquota@",
            Self::ProjectUsed => "projectused@",
            Self::ProjectQuota => "projectquota@",
            Self::ProjectObjUsed => "projectobjused@",
            Self::ProjectObjQuota => "projectobjquota@",
        }
    }

    /// Whether it is a limit, which [`Zfs::set_user_quotas`] can set, rather than what is used.
    pub const fn is_limit(self) -> bool {
        matches!(
            self,
            Self::UserQuota
                | Self::GroupQuota
                | Self::UserObjQuota
                | Self::GroupObjQuota
                | Self::ProjectQuota
                | Self::ProjectObjQuota
        )
    }

    const fn needs_feature(self) -> bool {
        !matches!(
            self,
            Self::UserUsed | Self::UserQuota | Self::GroupUsed | Self::GroupQuota
        )
    }
}

/// What [`Zfs::user_space`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserSpaceArgs<'a> {
    /// The filesystem or snapshot.
    pub resource: &'a str,
    /// The figure.
    pub quota_type: ZfsUserQuota,
}

/// One user's, group's or project's figure, from [`Zfs::user_space`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserSpace {
    /// The SMB domain of a SID, empty for a POSIX ID, which is all truenas_pylibzfs reads.
    pub domain: String,
    /// The user, group or project ID, or the RID within the domain.
    pub xid: u32,
    /// The bytes or objects.
    pub value: u64,
}

/// The figures of a filesystem or snapshot, read a batch at a time, from [`Zfs::user_space`]. After an error it ends.
#[derive(Debug)]
pub struct UserSpaces<'a> {
    zfs: &'a Zfs,
    resource: String,
    quota_type: ZfsUserQuota,
    cookie: u64,
    batch: vec::IntoIter<truenas_zfs_ioctl::UserAccount>,
    done: bool,
}

impl UserSpaces<'_> {
    fn read(&mut self) -> Result<(), Error> {
        let args = UserspaceArgs {
            name: &self.resource,
            quota_type: self.quota_type as u64,
            cookie: self.cookie,
        };
        let batch = match while_busy(|| self.zfs.device().userspace(&args)) {
            Err(truenas_zfs_ioctl::Error::Failed {
                errno: Errno::ENOTSUP, ..
            }) if self.quota_type.needs_feature() => {
                self.done = true;
                return Ok(());
            }
            result => result?,
        };
        self.done = batch.accounts.is_empty();
        self.cookie = batch.cookie;
        self.batch = batch.accounts.into_iter();
        Ok(())
    }
}

impl Iterator for UserSpaces<'_> {
    type Item = Result<UserSpace, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(account) = self.batch.next() {
                return Some(Ok(UserSpace {
                    domain: account.domain,
                    xid: account.rid,
                    value: account.space,
                }));
            }
            if self.done {
                return None;
            }
            if let Err(e) = self.read() {
                self.done = true;
                return Some(Err(e));
            }
        }
    }
}

/// What [`Zfs::user_quota`] reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserQuotaArgs<'a> {
    /// The filesystem or snapshot.
    pub resource: &'a str,
    /// The figure.
    pub quota_type: ZfsUserQuota,
    /// The user, group or project ID.
    pub xid: u32,
}

/// A user's, group's or project's limit for [`Zfs::set_user_quotas`], as truenas_pylibzfs takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserQuota {
    /// The limit, one of the `Quota` figures.
    pub quota_type: ZfsUserQuota,
    /// The user, group or project ID.
    pub xid: u32,
    /// The most bytes or objects, or 0 to remove the limit, as `none` removes it for `zfs set`.
    pub value: u64,
}

impl UserQuota {
    /// The name `zfs get` shows it by, such as `userquota@1000`.
    pub fn property(&self) -> String {
        format!("{}{}", self.quota_type.prefix(), self.xid)
    }

    /// The name the kernel takes it by, with the ID in hex and an empty domain after the dash
    /// (`zfs_prop_set_userquota`, `module/zfs/zfs_ioctl.c`).
    fn kernel_name(&self) -> String {
        format!("{}{:x}-", self.quota_type.prefix(), self.xid)
    }
}

/// What [`Zfs::set_user_quotas`] sets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetUserQuotasArgs<'a> {
    /// The filesystem.
    pub resource: &'a str,
    /// The limits.
    pub quotas: &'a [UserQuota],
}

impl Zfs {
    /// Reads a figure of user accounting of each user, group or project of a filesystem or snapshot that has one
    /// (`ZFS_IOC_USERSPACE_MANY`), a batch of up to 1000 at a time, as `zfs userspace` reads them
    /// (`zfs_userspace`, `lib/libzfs/libzfs_dataset.c`). A batch the kernel refuses with `EBUSY` while the
    /// filesystem is being unmounted is tried up to 50 times, 100 ms apart, as truenas_pylibzfs tries. A figure
    /// that needs a feature the pool does not have, so that the kernel fails with `ENOTSUP`, has no entries, as
    /// libzfs has none. The default limits are the `defaultuserquota` family of properties.
    ///
    /// # Errors
    ///
    /// The first batch is read here, so the kernel's failures come back from this call rather than from the
    /// iterator: [`Error::Ioctl`] with `ENOENT` when the resource does not exist, `EINVAL` for a volume, and
    /// `EACCES` for an encrypted filesystem whose key is not loaded. A later batch fails in the iterator, which
    /// then ends.
    pub fn user_space(&self, args: &UserSpaceArgs<'_>) -> Result<UserSpaces<'_>, Error> {
        let mut spaces = UserSpaces {
            zfs: self,
            resource: args.resource.to_owned(),
            quota_type: args.quota_type,
            cookie: 0,
            batch: Vec::new().into_iter(),
            done: false,
        };
        spaces.read()?;
        Ok(spaces)
    }

    /// Reads a figure of user accounting of one user, group or project (`ZFS_IOC_USERSPACE_ONE`), as `zfs get
    /// userquota@1000` does. A limit that is not set is 0, and the `defaultuserquota` family of properties then holds
    /// for the ID. Users need no permission to read their own figures and those of their groups. A read that fails with
    /// `EBUSY` is tried again as in [`Zfs::user_space`].
    ///
    /// # Errors
    ///
    /// [`Error::Ioctl`] with the errnos of [`Zfs::user_space`], and with `EPERM` for the figure of another ID without
    /// the permission to read it, `ENOTSUP` for one that needs a feature the pool does not have, and `EINVAL` for
    /// project ID 4294967295.
    pub fn user_quota(&self, args: &UserQuotaArgs<'_>) -> Result<u64, Error> {
        let args = UserspaceOneArgs {
            name: args.resource,
            quota_type: args.quota_type as u64,
            domain: "",
            rid: args.xid,
        };
        Ok(while_busy(|| self.device().userspace_one(&args))?)
    }

    /// Sets limits on what users, groups or projects may use of a filesystem (`ZFS_IOC_SET_PROP`), as
    /// truenas_pylibzfs's `set_userquotas` sets them, and logs `set <count> ZFS userquotas on <resource>` to the
    /// pool's history. It first reads the filesystem with `ZFS_IOC_OBJSET_STATS`, since the kernel can stop when a
    /// quota is set on an encrypted filesystem whose key is not loaded. A later limit for the same figure and ID
    /// replaces an earlier one, and the count logged is of those sent. The kernel sets each limit on its own, so when
    /// it cannot set some, it sets the others. An empty list sends nothing.
    ///
    /// # Errors
    ///
    /// [`Error::PropertyRefused`] with [`PropertyRefusal::Readonly`] for a figure that is not a limit, and with
    /// [`PropertyRefusal::NotFor`] for a resource that is not a filesystem, both by the name `zfs get` shows, such
    /// as `userused@1000`. [`Error::ResourceRefused`] with [`ResourceRefusal::KeyNotLoaded`] for an encrypted
    /// filesystem whose key is not loaded. All of these are before anything is set. [`Error::Ioctl`] with
    /// [`ItemsFailed`](truenas_zfs_ioctl::Error::ItemsFailed) naming each limit the kernel did not set by the name
    /// `zfs get` shows, such as `ENOTSUP` for a project limit without the `project_quota` feature and `EINVAL` for
    /// project ID 4294967295. [`Error::HistoryNotLogged`] when the limits were set but the line could not be
    /// logged.
    pub fn set_user_quotas(&self, args: &SetUserQuotasArgs<'_>) -> Result<(), Error> {
        if args.quotas.is_empty() {
            return Ok(());
        }
        if let Some(quota) = args.quotas.iter().find(|quota| !quota.quota_type.is_limit()) {
            return Err(refused(&quota.property(), PropertyRefusal::Readonly));
        }
        let resource = self.resource(&ResourceArgs {
            name: args.resource,
            props: ZfsPropSet::of(&[ZfsProp::Keystatus]),
            ..ResourceArgs::default()
        })?;
        if resource.kind() != ZfsType::Filesystem {
            return Err(refused(
                &args.quotas[0].property(),
                PropertyRefusal::NotFor(resource.kind()),
            ));
        }
        if resource.props().number(ZfsProp::Keystatus) == Some(ZFS_KEYSTATUS_UNAVAILABLE) {
            return Err(resource_refused(args.resource, ResourceRefusal::KeyNotLoaded));
        }
        let mut props = NvList::new();
        for quota in args.quotas {
            let triple = vec![quota.quota_type as u64, u64::from(quota.xid), quota.value];
            props.add(&quota.kernel_name(), triple).expect("a short name");
        }
        let result = self.device().set_props(&SetPropsArgs {
            name: args.resource,
            props: &props,
            received: false,
        });
        match result {
            Err(truenas_zfs_ioctl::Error::ItemsFailed {
                ioc,
                errno,
                failed,
                more,
            }) => Err(truenas_zfs_ioctl::Error::ItemsFailed {
                ioc,
                errno,
                failed: failed
                    .into_iter()
                    .map(|(name, errno)| {
                        let shown = args.quotas.iter().find(|quota| quota.kernel_name() == name);
                        (shown.map_or(name, UserQuota::property), errno)
                    })
                    .collect(),
                more,
            })?,
            result => result?,
        }
        self.log(|| format!("set {} ZFS userquotas on {}", props.len(), args.resource))
    }
}

#[cfg(test)]
mod tests;
