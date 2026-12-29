// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CStr;
use std::path::PathBuf;
use std::{fmt, io};

use truenas_nvpair::{DecodeError, EncodeError, NvList, NvValue};

use crate::kernel::abi::ModuleVersion;
use crate::kernel::ioc::Ioc;

const ZFS_ERR_BASE: i32 = 1024;

const ZFS_ERRORS: [&str; 29] = [
    "ZFS_ERR_CHECKPOINT_EXISTS",
    "ZFS_ERR_DISCARDING_CHECKPOINT",
    "ZFS_ERR_NO_CHECKPOINT",
    "ZFS_ERR_DEVRM_IN_PROGRESS",
    "ZFS_ERR_VDEV_TOO_BIG",
    "ZFS_ERR_IOC_CMD_UNAVAIL",
    "ZFS_ERR_IOC_ARG_UNAVAIL",
    "ZFS_ERR_IOC_ARG_REQUIRED",
    "ZFS_ERR_IOC_ARG_BADTYPE",
    "ZFS_ERR_WRONG_PARENT",
    "ZFS_ERR_FROM_IVSET_GUID_MISSING",
    "ZFS_ERR_FROM_IVSET_GUID_MISMATCH",
    "ZFS_ERR_SPILL_BLOCK_FLAG_MISSING",
    "ZFS_ERR_UNKNOWN_SEND_STREAM_FEATURE",
    "ZFS_ERR_EXPORT_IN_PROGRESS",
    "ZFS_ERR_BOOKMARK_SOURCE_NOT_ANCESTOR",
    "ZFS_ERR_STREAM_TRUNCATED",
    "ZFS_ERR_STREAM_LARGE_BLOCK_MISMATCH",
    "ZFS_ERR_RESILVER_IN_PROGRESS",
    "ZFS_ERR_REBUILD_IN_PROGRESS",
    "ZFS_ERR_BADPROP",
    "ZFS_ERR_VDEV_NOTSUP",
    "ZFS_ERR_NOT_USER_NAMESPACE",
    "ZFS_ERR_RESUME_EXISTS",
    "ZFS_ERR_CRYPTO_NOTSUP",
    "ZFS_ERR_RAIDZ_EXPAND_IN_PROGRESS",
    "ZFS_ERR_ASHIFT_MISMATCH",
    "ZFS_ERR_STREAM_LARGE_MICROZAP",
    "ZFS_ERR_TOO_MANY_SITOUTS",
];

/// An error number from the kernel, a POSIX `errno` or one of the ZFS codes from 1024 up (`zfs_errno_t` in
/// `include/sys/fs/zfs.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Errno(pub i32);

impl Errno {
    /// The caller lacks the privilege.
    pub const EPERM: Self = Self(1);
    /// No such file or directory.
    pub const ENOENT: Self = Self(2);
    /// No such process, which ends a list ioctl.
    pub const ESRCH: Self = Self(3);
    /// The call was interrupted by a signal.
    pub const EINTR: Self = Self(4);
    /// An I/O error.
    pub const EIO: Self = Self(5);
    /// No such device, as a vdev whose device is gone is.
    pub const ENXIO: Self = Self(6);
    /// The argument list is too long.
    pub const E2BIG: Self = Self(7);
    /// A descriptor that is not open, or not one of `/dev/zfs`.
    pub const EBADF: Self = Self(9);
    /// The pool is suspended.
    pub const EAGAIN: Self = Self(11);
    /// The output buffer is too small, or the kernel is out of memory.
    pub const ENOMEM: Self = Self(12);
    /// The caller lacks the privilege, for some checks.
    pub const EACCES: Self = Self(13);
    /// A dataset is in use, such as mounted or open.
    pub const EBUSY: Self = Self(16);
    /// The object exists, or the pool namespace has not changed.
    pub const EEXIST: Self = Self(17);
    /// Names in more than one pool, or snapshots of more than one dataset, where the ioctl takes one.
    pub const EXDEV: Self = Self(18);
    /// No vdev of the pool has the GUID.
    pub const ENODEV: Self = Self(19);
    /// An invalid argument or name.
    pub const EINVAL: Self = Self(22);
    /// A receive's destination changed since its most recent snapshot.
    pub const ETXTBSY: Self = Self(26);
    /// No space is left, a new quota or reservation does not fit what is used, or a channel program ran out of
    /// memory.
    pub const ENOSPC: Self = Self(28);
    /// The pool is imported read-only, or the volume is read-only.
    pub const EROFS: Self = Self(30);
    /// The reader of a send's pipe went away.
    pub const EPIPE: Self = Self(32);
    /// The argument is out of the function's domain, as a sector size larger than a vdev's is.
    pub const EDOM: Self = Self(33);
    /// The value is out of range.
    pub const ERANGE: Self = Self(34);
    /// The name is too long.
    pub const ENAMETOOLONG: Self = Self(36);
    /// A channel program failed while it ran.
    pub const ECHRNG: Self = Self(44);
    /// A checksum does not match, which ZFS calls `ECKSUM` and Linux `EBADE`.
    pub const ECKSUM: Self = Self(52);
    /// A channel program ran past its instruction limit.
    pub const ETIME: Self = Self(62);
    /// The value is too large for its type, as a device smaller than 64 MiB is for a vdev.
    pub const EOVERFLOW: Self = Self(75);
    /// The operation is not supported.
    pub const ENOTSUP: Self = Self(95);
    /// A quota was exceeded.
    pub const EDQUOT: Self = Self(122);
    /// The module is being unloaded.
    pub const ESHUTDOWN: Self = Self(108);
    /// The operation is already under way.
    pub const EALREADY: Self = Self(114);
    /// A remote I/O error, as the multihost check of a pool another host imported gives.
    pub const EREMOTEIO: Self = Self(121);
    /// The operation was canceled, as an error scrub of a pool with no error log is.
    pub const ECANCELED: Self = Self(125);
    /// The kernel does not have the ioctl.
    pub const ZFS_ERR_IOC_CMD_UNAVAIL: Self = Self(1029);
    /// The argument list holds a name the ioctl does not take.
    pub const ZFS_ERR_IOC_ARG_UNAVAIL: Self = Self(1030);
    /// The argument list lacks a name the ioctl needs.
    pub const ZFS_ERR_IOC_ARG_REQUIRED: Self = Self(1031);
    /// A pair of the argument list has the wrong type.
    pub const ZFS_ERR_IOC_ARG_BADTYPE: Self = Self(1032);
    /// A raw incremental stream's source snapshot has no IV set GUID, which a receive of it needs.
    pub const ZFS_ERR_FROM_IVSET_GUID_MISSING: Self = Self(1034);
    /// A raw incremental stream's source snapshot has another IV set GUID than the destination's.
    pub const ZFS_ERR_FROM_IVSET_GUID_MISMATCH: Self = Self(1035);
    /// A raw stream lacks the flag of spill blocks that its sender should have set.
    pub const ZFS_ERR_SPILL_BLOCK_FLAG_MISSING: Self = Self(1036);
    /// Another thread is exporting the pool.
    pub const ZFS_ERR_EXPORT_IN_PROGRESS: Self = Self(1038);
    /// A receive's stream ended before its end record.
    pub const ZFS_ERR_STREAM_TRUNCATED: Self = Self(1040);
    /// An incremental stream lacks the large blocks that the receive it adds to took.
    pub const ZFS_ERR_STREAM_LARGE_BLOCK_MISMATCH: Self = Self(1041);
    /// A receive would resume a filesystem that holds no partial state, which only a forced receive replaces.
    pub const ZFS_ERR_RESUME_EXISTS: Self = Self(1047);
    /// A raw stream's encryption parameters are ones the pool does not support.
    pub const ZFS_ERR_CRYPTO_NOTSUP: Self = Self(1048);
    /// A send of a snapshot with large microzaps lacks the flag that lets the stream carry them.
    pub const ZFS_ERR_STREAM_LARGE_MICROZAP: Self = Self(1051);

    /// The name of a ZFS error code, such as `ZFS_ERR_IOC_CMD_UNAVAIL`.
    pub fn zfs_name(self) -> Option<&'static str> {
        let index = usize::try_from(self.0.checked_sub(ZFS_ERR_BASE)?).ok()?;
        ZFS_ERRORS.get(index).copied()
    }
}

impl fmt::Display for Errno {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.zfs_name() {
            Some(name) => write!(f, "{name} ({})", self.0),
            None => io::Error::from_raw_os_error(self.0).fmt(f),
        }
    }
}

/// What went wrong.
#[derive(Debug)]
pub enum Error {
    /// The version of the ZFS module could not be read, which usually means that it is not loaded.
    NoModule {
        /// The version file.
        path: PathBuf,
        /// Why reading it failed.
        source: io::Error,
    },
    /// The module's version file holds something other than a version.
    BadVersion(String),
    /// The loaded module is not a ZFS 2.4 release, so the structures this crate passes may not match it.
    UnsupportedModule(ModuleVersion),
    /// The running kernel is older than Linux 6.18, the oldest these crates support, or its release does not parse.
    UnsupportedKernel(String),
    /// The ZFS device could not be opened.
    Open {
        /// The device.
        path: PathBuf,
        /// Why opening it failed.
        source: io::Error,
    },
    /// A sysfs file of the module could not be read or holds something unexpected.
    Sysfs {
        /// The file.
        path: PathBuf,
        /// Why reading it failed.
        source: io::Error,
    },
    /// A name or other text does not fit the ioctl's buffer for it or contains a NUL byte, at which the kernel
    /// would cut it.
    BadName(String),
    /// An argument list could not be packed.
    Encode {
        /// The ioctl.
        ioc: Ioc,
        /// Why packing failed.
        source: EncodeError,
    },
    /// The kernel returned a list that does not unpack.
    Decode {
        /// The ioctl.
        ioc: Ioc,
        /// Why unpacking failed.
        source: DecodeError,
    },
    /// The kernel returned something this crate cannot read, such as a name that is not UTF-8.
    BadReply {
        /// The ioctl.
        ioc: Ioc,
        /// What was wrong.
        what: &'static str,
    },
    /// The kernel does not have the ioctl (`ZFS_ERR_IOC_CMD_UNAVAIL`).
    Unsupported(Ioc),
    /// The kernel refused the argument list (`ZFS_ERR_IOC_ARG_UNAVAIL`, `ZFS_ERR_IOC_ARG_REQUIRED` or
    /// `ZFS_ERR_IOC_ARG_BADTYPE`).
    BadArgs {
        /// The ioctl.
        ioc: Ioc,
        /// Which of the three codes the kernel returned.
        errno: Errno,
    },
    /// The kernel failed the ioctl.
    Failed {
        /// The ioctl.
        ioc: Ioc,
        /// The error number.
        errno: Errno,
    },
    /// No `memfd_secret` memory could be had for a key, which is `ENOSYS` where the kernel has none. A key is never
    /// put in other memory.
    SecretMemory(Errno),
    /// The kernel failed some or all of the items of an ioctl that takes a list of them, and named each one that
    /// failed: the properties `ZFS_IOC_SET_PROP`, `ZFS_IOC_CREATE` and `ZFS_IOC_CLONE` did not set, the snapshots
    /// and bookmarks that `ZFS_IOC_SNAPSHOT`, `ZFS_IOC_DESTROY_SNAPS`, `ZFS_IOC_DESTROY_BOOKMARKS`, `ZFS_IOC_HOLD`
    /// and `ZFS_IOC_RELEASE` failed on, or the vdevs that `ZFS_IOC_POOL_TRIM` failed on, by GUID. The call that returns
    /// it says what became of the other items.
    ItemsFailed {
        /// The ioctl.
        ioc: Ioc,
        /// The error number the ioctl returned.
        errno: Errno,
        /// Each item that failed, with why, in the order of the kernel's list.
        failed: Vec<(String, Errno)>,
        /// How many more failed than fit in the output buffer, which the kernel counts in place of naming them
        /// (`N_MORE_ERRORS`; `nvlist_smush`, `module/zfs/zfs_ioctl.c`).
        more: u32,
    },
    /// `ZFS_IOC_PROMOTE` refused because a snapshot of the clone has the name of a snapshot of its origin that the
    /// clone would take over (`EEXIST`).
    PromoteConflict {
        /// The clone's snapshot whose name is taken.
        snapshot: String,
    },
    /// A channel program failed, with the kernel's output list: the error under `error`, or for a program stopped at
    /// its instruction limit, what it had returned (`zcp_eval`, `module/zfs/zcp.c`).
    ProgramFailed {
        /// `EINVAL` for a syntax error or an argument Lua cannot take, `ECHRNG` for an error while it ran, `ETIME`
        /// past its instruction limit and `ENOSPC` past its memory limit.
        errno: Errno,
        /// The output list.
        output: NvList,
    },
    /// The kernel failed an import, and copied out the configuration it was given with what the load of the pool found
    /// (`zfs_ioc_pool_import`, `module/zfs/zfs_ioctl.c`).
    ImportFailed {
        /// The error number, which [`ZfsDevice::pool_import`](crate::ZfsDevice::pool_import) explains.
        errno: Errno,
        /// The configuration, whose `load_info` says why the pool could not be loaded, unless the import failed before
        /// it loaded the pool. The `load_info` is then the one that the configuration was sent with, if any.
        config: NvList,
    },
}

/// The name under which the kernel counts the failures it left out of an error list (`ZPROP_N_MORE_ERRORS`,
/// `include/sys/fs/zfs.h`).
pub(crate) const N_MORE_ERRORS: &str = "N_MORE_ERRORS";

pub(crate) fn error_list(ioc: Ioc, list: &NvList) -> Result<(Vec<(String, Errno)>, u32), Error> {
    let mut failed = Vec::new();
    let mut more = 0;
    for pair in list {
        let number = match pair.value() {
            NvValue::Int32(n) => Some(*n),
            NvValue::Int64(n) => i32::try_from(*n).ok(),
            _ => None,
        };
        match (pair.name_str(), number) {
            (Some(N_MORE_ERRORS), Some(n)) => more = u32::try_from(n).unwrap_or(0),
            (Some(name), Some(n)) => failed.push((name.to_owned(), Errno(n))),
            _ => {
                return Err(Error::BadReply {
                    ioc,
                    what: "an error list entry that is not a UTF-8 name with an error number",
                });
            }
        }
    }
    Ok((failed, more))
}

impl Error {
    pub(crate) fn from_errno(ioc: Ioc, errno: Errno) -> Self {
        match errno {
            Errno::ZFS_ERR_IOC_CMD_UNAVAIL => Self::Unsupported(ioc),
            Errno::ZFS_ERR_IOC_ARG_UNAVAIL | Errno::ZFS_ERR_IOC_ARG_REQUIRED | Errno::ZFS_ERR_IOC_ARG_BADTYPE => {
                Self::BadArgs { ioc, errno }
            }
            _ => Self::Failed { ioc, errno },
        }
    }

    pub(crate) fn items(ioc: Ioc, errno: Errno, list: &NvList) -> Self {
        let (failed, more) = match error_list(ioc, list) {
            Ok(found) => found,
            Err(e) => return e,
        };
        if failed.is_empty() && more == 0 {
            Self::from_errno(ioc, errno)
        } else {
            Self::ItemsFailed {
                ioc,
                errno,
                failed,
                more,
            }
        }
    }

    /// The error number the kernel returned, if it failed the ioctl.
    pub fn errno(&self) -> Option<Errno> {
        match self {
            Self::Unsupported(_) => Some(Errno::ZFS_ERR_IOC_CMD_UNAVAIL),
            Self::BadArgs { errno, .. }
            | Self::Failed { errno, .. }
            | Self::ItemsFailed { errno, .. }
            | Self::ProgramFailed { errno, .. }
            | Self::ImportFailed { errno, .. } => Some(*errno),
            Self::PromoteConflict { .. } => Some(Errno::EEXIST),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoModule { path, .. } => write!(f, "cannot read the ZFS module version from {}", path.display()),
            Self::BadVersion(text) => write!(f, "the ZFS module version {text:?} does not parse"),
            Self::UnsupportedModule(version) => write!(f, "ZFS module {version} is not a ZFS 2.4 release"),
            Self::UnsupportedKernel(release) => write!(f, "kernel {release:?} is not Linux 6.18 or later"),
            Self::Open { path, .. } => write!(f, "cannot open {}", path.display()),
            Self::Sysfs { path, .. } => write!(f, "cannot read {}", path.display()),
            Self::BadName(name) => write!(f, "{name:?} is not text the kernel can take"),
            Self::Encode { ioc, .. } => write!(f, "cannot pack the arguments of {ioc}"),
            Self::Decode { ioc, .. } => write!(f, "cannot unpack the result of {ioc}"),
            Self::BadReply { ioc, what } => write!(f, "{ioc} returned {what}"),
            Self::Unsupported(ioc) => write!(f, "the ZFS module does not have {ioc}"),
            Self::BadArgs { ioc, errno } | Self::Failed { ioc, errno } => write!(f, "{ioc} failed: {errno}"),
            Self::SecretMemory(errno) => write!(f, "cannot have memfd_secret memory for a key: {errno}"),
            Self::ItemsFailed { ioc, failed, more, .. } => {
                write!(f, "{ioc} failed for ")?;
                for (i, (name, errno)) in failed.iter().enumerate() {
                    write!(f, "{}{name}: {errno}", if i == 0 { "" } else { "; " })?;
                }
                match more {
                    0 => Ok(()),
                    more => write!(f, "; and {more} more"),
                }
            }
            Self::PromoteConflict { snapshot } => write!(
                f,
                "{} failed: the clone's snapshot {snapshot} has the name of one of its origin's",
                Ioc::Promote
            ),
            Self::ProgramFailed { errno, output } => {
                write!(f, "{} failed: {errno}", Ioc::ChannelProgram)?;
                match output.lookup::<&CStr>("error") {
                    Ok(message) => write!(f, ": {}", message.to_string_lossy()),
                    Err(_) => Ok(()),
                }
            }
            Self::ImportFailed { errno, .. } => write!(f, "{} failed: {errno}", Ioc::PoolImport),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NoModule { source, .. } | Self::Open { source, .. } | Self::Sysfs { source, .. } => Some(source),
            Self::Encode { source, .. } => Some(source),
            Self::Decode { source, .. } => Some(source),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{enum_body, zfs_source};
    use truenas_ros::libc;

    #[test]
    fn each_posix_errno_constant_is_the_number_linux_gives_its_name() {
        let pairs = [
            (Errno::EPERM, libc::EPERM),
            (Errno::ENOENT, libc::ENOENT),
            (Errno::ESRCH, libc::ESRCH),
            (Errno::EINTR, libc::EINTR),
            (Errno::EIO, libc::EIO),
            (Errno::ENXIO, libc::ENXIO),
            (Errno::E2BIG, libc::E2BIG),
            (Errno::EBADF, libc::EBADF),
            (Errno::EAGAIN, libc::EAGAIN),
            (Errno::ENOMEM, libc::ENOMEM),
            (Errno::EACCES, libc::EACCES),
            (Errno::EBUSY, libc::EBUSY),
            (Errno::EEXIST, libc::EEXIST),
            (Errno::EXDEV, libc::EXDEV),
            (Errno::ENODEV, libc::ENODEV),
            (Errno::EINVAL, libc::EINVAL),
            (Errno::ETXTBSY, libc::ETXTBSY),
            (Errno::ENOSPC, libc::ENOSPC),
            (Errno::EROFS, libc::EROFS),
            (Errno::EPIPE, libc::EPIPE),
            (Errno::EDOM, libc::EDOM),
            (Errno::ERANGE, libc::ERANGE),
            (Errno::ENAMETOOLONG, libc::ENAMETOOLONG),
            (Errno::ECHRNG, libc::ECHRNG),
            (Errno::ECKSUM, libc::EBADE),
            (Errno::ETIME, libc::ETIME),
            (Errno::EOVERFLOW, libc::EOVERFLOW),
            (Errno::ENOTSUP, libc::EOPNOTSUPP),
            (Errno::EDQUOT, libc::EDQUOT),
            (Errno::ESHUTDOWN, libc::ESHUTDOWN),
            (Errno::EALREADY, libc::EALREADY),
            (Errno::EREMOTEIO, libc::EREMOTEIO),
            (Errno::ECANCELED, libc::ECANCELED),
        ];
        for (constant, linux) in pairs {
            assert_eq!(constant, Errno(linux));
        }
    }

    #[test]
    fn zfs_error_names_match_the_zfs_tree() {
        let Some(header) = zfs_source("include/sys/fs/zfs.h") else {
            return;
        };
        let body = enum_body(&header, "typedef enum {", "} zfs_errno_t;");
        let names: Vec<&str> = body
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("ZFS_ERR_"))
            .map(|l| l.split([',', ' ']).next().unwrap())
            .collect();
        assert!(body.contains("ZFS_ERR_CHECKPOINT_EXISTS = 1024,"));
        assert_eq!(names, ZFS_ERRORS);
    }

    #[test]
    fn ioctl_argument_errors_are_told_apart_from_a_missing_ioctl() {
        let ioc = Ioc::PoolGetProps;
        assert!(matches!(
            Error::from_errno(ioc, Errno(1029)),
            Error::Unsupported(Ioc::PoolGetProps)
        ));
        for code in 1030..=1032 {
            assert!(matches!(Error::from_errno(ioc, Errno(code)), Error::BadArgs { errno, .. } if errno.0 == code));
        }
        assert!(matches!(
            Error::from_errno(ioc, Errno::ENOENT),
            Error::Failed {
                errno: Errno::ENOENT,
                ..
            }
        ));
        assert_eq!(Errno(1029).zfs_name(), Some("ZFS_ERR_IOC_CMD_UNAVAIL"));
        assert_eq!(Errno(1053).zfs_name(), None);
    }

    #[test]
    fn each_named_error_has_the_number_of_its_name() {
        for (errno, name) in [
            (Errno::ZFS_ERR_EXPORT_IN_PROGRESS, "ZFS_ERR_EXPORT_IN_PROGRESS"),
            (
                Errno::ZFS_ERR_FROM_IVSET_GUID_MISSING,
                "ZFS_ERR_FROM_IVSET_GUID_MISSING",
            ),
            (
                Errno::ZFS_ERR_FROM_IVSET_GUID_MISMATCH,
                "ZFS_ERR_FROM_IVSET_GUID_MISMATCH",
            ),
            (
                Errno::ZFS_ERR_SPILL_BLOCK_FLAG_MISSING,
                "ZFS_ERR_SPILL_BLOCK_FLAG_MISSING",
            ),
            (Errno::ZFS_ERR_STREAM_TRUNCATED, "ZFS_ERR_STREAM_TRUNCATED"),
            (
                Errno::ZFS_ERR_STREAM_LARGE_BLOCK_MISMATCH,
                "ZFS_ERR_STREAM_LARGE_BLOCK_MISMATCH",
            ),
            (Errno::ZFS_ERR_RESUME_EXISTS, "ZFS_ERR_RESUME_EXISTS"),
            (Errno::ZFS_ERR_CRYPTO_NOTSUP, "ZFS_ERR_CRYPTO_NOTSUP"),
            (Errno::ZFS_ERR_STREAM_LARGE_MICROZAP, "ZFS_ERR_STREAM_LARGE_MICROZAP"),
        ] {
            assert_eq!(errno.zfs_name(), Some(name));
        }
        assert_eq!(
            io::Error::from_raw_os_error(Errno::EPIPE.0).kind(),
            io::ErrorKind::BrokenPipe
        );
        assert_eq!(
            io::Error::from_raw_os_error(Errno::ETXTBSY.0).kind(),
            io::ErrorKind::ExecutableFileBusy
        );
        assert_eq!(
            io::Error::from_raw_os_error(Errno::ECKSUM.0).to_string(),
            "Invalid exchange (os error 52)"
        );
        assert_eq!(
            io::Error::from_raw_os_error(Errno::EDQUOT.0).kind(),
            io::ErrorKind::QuotaExceeded
        );
    }
}
