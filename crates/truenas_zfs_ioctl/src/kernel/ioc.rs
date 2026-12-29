// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;

use truenas_nvpair::NvList;

use crate::pool::action::TRIM_VDEVS;

macro_rules! iocs {
    ($($variant:ident = $number:literal => $name:literal,)*) => {
        /// An ioctl this crate sends, numbered as in `zfs_ioc_t` (`include/sys/fs/zfs.h`).
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u32)]
        pub enum Ioc {
            $(
                #[doc = concat!("`", $name, "`")]
                $variant = $number,
            )*
        }

        impl Ioc {
            /// The name in `zfs_ioc_t`, such as `ZFS_IOC_POOL_STATS`.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)*
                }
            }

            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$variant,)*];
        }
    };
}

iocs! {
    PoolCreate = 0x5a00 => "ZFS_IOC_POOL_CREATE",
    PoolDestroy = 0x5a01 => "ZFS_IOC_POOL_DESTROY",
    PoolImport = 0x5a02 => "ZFS_IOC_POOL_IMPORT",
    PoolExport = 0x5a03 => "ZFS_IOC_POOL_EXPORT",
    PoolConfigs = 0x5a04 => "ZFS_IOC_POOL_CONFIGS",
    PoolStats = 0x5a05 => "ZFS_IOC_POOL_STATS",
    PoolTryimport = 0x5a06 => "ZFS_IOC_POOL_TRYIMPORT",
    PoolUpgrade = 0x5a09 => "ZFS_IOC_POOL_UPGRADE",
    PoolGetHistory = 0x5a0a => "ZFS_IOC_POOL_GET_HISTORY",
    VdevAdd = 0x5a0b => "ZFS_IOC_VDEV_ADD",
    VdevRemove = 0x5a0c => "ZFS_IOC_VDEV_REMOVE",
    VdevSetState = 0x5a0d => "ZFS_IOC_VDEV_SET_STATE",
    VdevAttach = 0x5a0e => "ZFS_IOC_VDEV_ATTACH",
    VdevDetach = 0x5a0f => "ZFS_IOC_VDEV_DETACH",
    ObjsetStats = 0x5a12 => "ZFS_IOC_OBJSET_STATS",
    ObjsetZplprops = 0x5a13 => "ZFS_IOC_OBJSET_ZPLPROPS",
    DatasetListNext = 0x5a14 => "ZFS_IOC_DATASET_LIST_NEXT",
    SnapshotListNext = 0x5a15 => "ZFS_IOC_SNAPSHOT_LIST_NEXT",
    SetProp = 0x5a16 => "ZFS_IOC_SET_PROP",
    Create = 0x5a17 => "ZFS_IOC_CREATE",
    Destroy = 0x5a18 => "ZFS_IOC_DESTROY",
    Rollback = 0x5a19 => "ZFS_IOC_ROLLBACK",
    Rename = 0x5a1a => "ZFS_IOC_RENAME",
    ErrorLog = 0x5a20 => "ZFS_IOC_ERROR_LOG",
    Clear = 0x5a21 => "ZFS_IOC_CLEAR",
    Promote = 0x5a22 => "ZFS_IOC_PROMOTE",
    Snapshot = 0x5a23 => "ZFS_IOC_SNAPSHOT",
    DsobjToDsname = 0x5a24 => "ZFS_IOC_DSOBJ_TO_DSNAME",
    ObjToPath = 0x5a25 => "ZFS_IOC_OBJ_TO_PATH",
    PoolSetProps = 0x5a26 => "ZFS_IOC_POOL_SET_PROPS",
    PoolGetProps = 0x5a27 => "ZFS_IOC_POOL_GET_PROPS",
    InheritProp = 0x5a2b => "ZFS_IOC_INHERIT_PROP",
    UserspaceOne = 0x5a2d => "ZFS_IOC_USERSPACE_ONE",
    UserspaceMany = 0x5a2e => "ZFS_IOC_USERSPACE_MANY",
    Hold = 0x5a30 => "ZFS_IOC_HOLD",
    Release = 0x5a31 => "ZFS_IOC_RELEASE",
    GetHolds = 0x5a32 => "ZFS_IOC_GET_HOLDS",
    ObjsetRecvdProps = 0x5a33 => "ZFS_IOC_OBJSET_RECVD_PROPS",
    SpaceWritten = 0x5a39 => "ZFS_IOC_SPACE_WRITTEN",
    SpaceSnaps = 0x5a3a => "ZFS_IOC_SPACE_SNAPS",
    DestroySnaps = 0x5a3b => "ZFS_IOC_DESTROY_SNAPS",
    SendProgress = 0x5a3e => "ZFS_IOC_SEND_PROGRESS",
    LogHistory = 0x5a3f => "ZFS_IOC_LOG_HISTORY",
    SendNew = 0x5a40 => "ZFS_IOC_SEND_NEW",
    SendSpace = 0x5a41 => "ZFS_IOC_SEND_SPACE",
    Clone = 0x5a42 => "ZFS_IOC_CLONE",
    GetBookmarks = 0x5a44 => "ZFS_IOC_GET_BOOKMARKS",
    DestroyBookmarks = 0x5a45 => "ZFS_IOC_DESTROY_BOOKMARKS",
    RecvNew = 0x5a46 => "ZFS_IOC_RECV_NEW",
    PoolSync = 0x5a47 => "ZFS_IOC_POOL_SYNC",
    ChannelProgram = 0x5a48 => "ZFS_IOC_CHANNEL_PROGRAM",
    LoadKey = 0x5a49 => "ZFS_IOC_LOAD_KEY",
    UnloadKey = 0x5a4a => "ZFS_IOC_UNLOAD_KEY",
    ChangeKey = 0x5a4b => "ZFS_IOC_CHANGE_KEY",
    PoolTrim = 0x5a50 => "ZFS_IOC_POOL_TRIM",
    GetBookmarkProps = 0x5a52 => "ZFS_IOC_GET_BOOKMARK_PROPS",
    Wait = 0x5a53 => "ZFS_IOC_WAIT",
    VdevGetProps = 0x5a55 => "ZFS_IOC_VDEV_GET_PROPS",
    PoolScrub = 0x5a57 => "ZFS_IOC_POOL_SCRUB",
    PoolPrefetch = 0x5a58 => "ZFS_IOC_POOL_PREFETCH",
    DdtPrune = 0x5a59 => "ZFS_IOC_DDT_PRUNE",
    EventsNext = 0x5a81 => "ZFS_IOC_EVENTS_NEXT",
    EventsSeek = 0x5a83 => "ZFS_IOC_EVENTS_SEEK",
}

impl Ioc {
    /// The request number passed to `ioctl(2)`.
    pub fn number(self) -> u32 {
        self as u32
    }

    /// The list in which a failed call names each item that failed, with its error. It is the output list for the
    /// snapshots, bookmarks, holds and properties of `zfs_ioc_snapshot`, `zfs_ioc_destroy_snaps`,
    /// `zfs_ioc_destroy_bookmarks`, `zfs_ioc_hold`, `zfs_ioc_release`, `zfs_ioc_set_prop`, `zfs_ioc_create` and
    /// `zfs_ioc_clone`, and a list in it for the vdevs of `zfs_ioc_pool_trim` (`module/zfs/zfs_ioctl.c`).
    pub(crate) fn failed_items(self, output: &NvList) -> Option<&NvList> {
        match self {
            Self::Snapshot
            | Self::DestroySnaps
            | Self::DestroyBookmarks
            | Self::Hold
            | Self::Release
            | Self::SetProp
            | Self::Create
            | Self::Clone => Some(output),
            Self::PoolTrim => output.lookup(TRIM_VDEVS).ok(),
            _ => None,
        }
    }
}

impl fmt::Display for Ioc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::testing::{enum_body, zfs_source};

    fn linux_numbers(body: &str) -> HashMap<String, u32> {
        let mut numbers: HashMap<String, u32> = HashMap::new();
        let mut next = 0;
        let mut freebsd = false;
        for line in body.lines().map(str::trim) {
            match line {
                "#ifdef __FreeBSD__" => freebsd = true,
                "#else" | "#endif" => freebsd = false,
                _ if freebsd || !line.starts_with("ZFS_IOC") => {}
                _ => {
                    let decl = line.split(',').next().unwrap();
                    let (name, number) = match decl.split_once('=') {
                        None => (decl.trim(), next),
                        Some((name, value)) => {
                            let value = value.trim();
                            let number = if value == "('Z' << 8)" {
                                u32::from(b'Z') << 8
                            } else if let Some((base, add)) = value.split_once(" + 0x") {
                                numbers[base] + u32::from_str_radix(add, 16).unwrap()
                            } else {
                                numbers[value]
                            };
                            (name.trim(), number)
                        }
                    };
                    numbers.insert(name.to_owned(), number);
                    next = number + 1;
                }
            }
        }
        numbers
    }

    #[test]
    fn ioctl_numbers_match_the_zfs_tree() {
        let Some(header) = zfs_source("include/sys/fs/zfs.h") else {
            return;
        };
        let numbers = linux_numbers(enum_body(&header, "typedef enum zfs_ioc {", "} zfs_ioc_t;"));
        assert_eq!(numbers["ZFS_IOC_FIRST"], 0x5a00);
        for &ioc in Ioc::ALL {
            assert_eq!(numbers.get(ioc.name()), Some(&ioc.number()), "{ioc}");
        }
    }
}
