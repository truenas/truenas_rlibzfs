// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! What users, groups and projects use of a filesystem, and may use.

use std::ffi::{c_char, c_int};
use std::iter::{self, Peekable};
use std::mem::MaybeUninit;

use truenas_rlibzfs::{
    SetUserQuotasArgs, UserQuota, UserQuotaArgs, UserSpace, UserSpaceArgs, UserSpaces, ZfsUserQuota,
};

use crate::block::Owned;
use crate::call::{answer, close, opened, pointer, status};
use crate::give::{Names, array, give, name, names_of};
use crate::handle::{library, rlibzfs};
use crate::listing::{Listing, listing};
use crate::take::{self, arg, choice, each, take};

/// A figure of user accounting: what a user, group or project uses, or the most that it may use. It is in bytes, or
/// for the `OBJ` figures in objects.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_user_quota_type {
    /// What a user uses, `userused@`.
    RLIBZFS_USER_USED = 1,
    /// A user's limit, `userquota@`.
    RLIBZFS_USER_QUOTA = 2,
    /// What a group uses, `groupused@`.
    RLIBZFS_GROUP_USED = 3,
    /// A group's limit, `groupquota@`.
    RLIBZFS_GROUP_QUOTA = 4,
    /// What a user uses, `userobjused@`.
    RLIBZFS_USER_OBJ_USED = 5,
    /// A user's limit, `userobjquota@`.
    RLIBZFS_USER_OBJ_QUOTA = 6,
    /// What a group uses, `groupobjused@`.
    RLIBZFS_GROUP_OBJ_USED = 7,
    /// A group's limit, `groupobjquota@`.
    RLIBZFS_GROUP_OBJ_QUOTA = 8,
    /// What a project uses, `projectused@`.
    RLIBZFS_PROJECT_USED = 9,
    /// A project's limit, `projectquota@`.
    RLIBZFS_PROJECT_QUOTA = 10,
    /// What a project uses, `projectobjused@`.
    RLIBZFS_PROJECT_OBJ_USED = 11,
    /// A project's limit, `projectobjquota@`.
    RLIBZFS_PROJECT_OBJ_QUOTA = 12,
}

choice!(ZfsUserQuota => rlibzfs_user_quota_type {
    UserUsed: RLIBZFS_USER_USED,
    UserQuota: RLIBZFS_USER_QUOTA,
    GroupUsed: RLIBZFS_GROUP_USED,
    GroupQuota: RLIBZFS_GROUP_QUOTA,
    UserObjUsed: RLIBZFS_USER_OBJ_USED,
    UserObjQuota: RLIBZFS_USER_OBJ_QUOTA,
    GroupObjUsed: RLIBZFS_GROUP_OBJ_USED,
    GroupObjQuota: RLIBZFS_GROUP_OBJ_QUOTA,
    ProjectUsed: RLIBZFS_PROJECT_USED,
    ProjectQuota: RLIBZFS_PROJECT_QUOTA,
    ProjectObjUsed: RLIBZFS_PROJECT_OBJ_USED,
    ProjectObjQuota: RLIBZFS_PROJECT_OBJ_QUOTA,
});

static PREFIXES: Names = Names::new(|| names_of(|quota: ZfsUserQuota| Some(quota.prefix())));

/// What the property names of a figure start with, such as `userquota@`, which an ID follows, or NULL for a figure that
/// is not listed. It is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_user_quota_prefix(quota_type: MaybeUninit<rlibzfs_user_quota_type>) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    unsafe { name(&PREFIXES, quota_type) }
}

/// What `rlibzfs_user_space()` lists.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_user_space_args {
    /// The filesystem or snapshot. It has to be given.
    pub resource: *const c_char,
    /// The figure. It has to be given.
    pub quota_type: MaybeUninit<rlibzfs_user_quota_type>,
}

/// The figure of one user, group or project.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_user_space {
    /// The SMB domain of a SID, which is empty for a POSIX ID.
    pub domain: *const c_char,
    /// The ID of the user, group or project, or the RID within the domain.
    pub xid: u32,
    /// The bytes or objects.
    pub value: u64,
}

give!(UserSpace => rlibzfs_user_space { domain, xid, value });

/// A listing of what users, groups or projects use, or may use.
#[derive(Debug)]
pub struct rlibzfs_user_spaces {
    list: Listing<Peekable<UserSpaces<'static>>, UserSpace>,
    many: Option<Owned<*const rlibzfs_user_space>>,
}

/// The most figures that one read returns, which is as many as the kernel returns at once.
const MANY: usize = 1000;

/// Lists one figure of every user, group or project that has it. A figure that needs a feature that the pool lacks has
/// none. It ends after an item that failed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_user_space(
    zfs: *const rlibzfs,
    args: *const rlibzfs_user_space_args,
) -> *mut rlibzfs_user_spaces {
    // SAFETY: the caller keeps the header's rules.
    opened(|| unsafe {
        let args = take!(args, rlibzfs_user_space_args => UserSpaceArgs { resource, quota_type });
        let list = Listing::open(zfs, |zfs| Ok(zfs.user_space(&args)?.peekable()))?;
        Ok(rlibzfs_user_spaces { list, many: None })
    })
}

/// The next figure, which lasts until the next read or the close.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_user_spaces_read(list: *mut rlibzfs_user_spaces) -> *const rlibzfs_user_space {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { listing(list)?.list.read() })
}

/// The next figures as an array, and in `count` how many they are, which takes far fewer calls than reading them one by
/// one. They last until the next read or the close. When reading fails after some figures, it returns those, and the
/// next read fails.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_user_spaces_read_many(
    list: *mut rlibzfs_user_spaces,
    count: *mut usize,
) -> *const rlibzfs_user_space {
    let mut found = 0;
    // SAFETY: the caller keeps the header's rules.
    let many = pointer(|| unsafe {
        let rlibzfs_user_spaces { list, many } = listing(list)?;
        let figures = list.items();
        let Some(first) = figures.next().transpose()? else {
            return Ok(None);
        };
        let rest = iter::from_fn(|| figures.next_if(Result::is_ok)?.ok());
        let next = Owned::new(|arena| {
            let (items, count) = array(iter::once(first).chain(rest).take(MANY), arena);
            found = count;
            items
        });
        Ok(Some((*many.insert(next).as_ptr()).cast_mut()))
    });
    // SAFETY: as above.
    if let Some(count) = unsafe { count.as_mut() } {
        *count = found;
    }
    many
}

/// Ends a listing. NULL is ignored.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_user_spaces_close(list: *mut rlibzfs_user_spaces) {
    // SAFETY: the caller keeps the header's rules.
    unsafe { close(list) };
}

/// What `rlibzfs_user_quota()` reads.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_user_quota_args {
    /// The filesystem or snapshot. It has to be given.
    pub resource: *const c_char,
    /// The figure. It has to be given.
    pub quota_type: MaybeUninit<rlibzfs_user_quota_type>,
    /// The ID of the user, group or project.
    pub xid: u32,
}

/// Reads one figure of one user, group or project, which is 0 for a limit that is not set. Users need no permission to
/// read their own figures and those of their groups. A figure that needs a feature that the pool lacks fails with
/// `ENOTSUP`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_user_quota(
    zfs: *const rlibzfs,
    args: *const rlibzfs_user_quota_args,
    value: *mut u64,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    unsafe {
        answer(value, || {
            let args = take!(args, rlibzfs_user_quota_args => UserQuotaArgs { resource, quota_type, xid });
            Ok(library(zfs)?.user_quota(&args)?)
        })
    }
}

/// A limit for one user, group or project.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_user_quota {
    /// The figure, which has to be a limit.
    pub quota_type: MaybeUninit<rlibzfs_user_quota_type>,
    /// The ID of the user, group or project.
    pub xid: u32,
    /// The most bytes or objects, or 0 for no limit.
    pub value: u64,
}

/// What `rlibzfs_set_user_quotas()` sets.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_set_user_quotas_args {
    /// The filesystem. It has to be given.
    pub resource: *const c_char,
    /// The limits. The last one of a figure for an ID counts.
    pub quotas: *const rlibzfs_user_quota,
    /// How many there are.
    pub num_quotas: usize,
}

/// Sets what users, groups or projects may use of a filesystem. The kernel sets each limit on its own, so when
/// `failures` lists some that it could not set, by a name such as `userquota@1000`, the others are set.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_set_user_quotas(
    zfs: *const rlibzfs,
    args: *const rlibzfs_set_user_quotas_args,
) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let rlibzfs_set_user_quotas_args {
            resource,
            quotas,
            num_quotas,
        } = take::args(args);
        let quotas = each(quotas, num_quotas, |quota| {
            Ok(take!(quota, rlibzfs_user_quota => UserQuota { quota_type, xid, value }))
        });
        Ok(library(zfs)?.set_user_quotas(&SetUserQuotasArgs {
            resource: arg!(resource),
            quotas: &quotas.map_err(|fail| fail.at("quotas"))?,
        })?)
    })
}

#[cfg(test)]
mod tests;
