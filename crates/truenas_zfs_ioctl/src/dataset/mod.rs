// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod create;
pub(crate) mod destroy;
pub(crate) mod key;
pub(crate) mod rename;
pub(crate) mod set;
pub(crate) mod userspace;

use std::fmt;

use truenas_nvpair::NvList;

use crate::device::ZfsDevice;
use crate::error::{Errno, Error};
use crate::kernel::call::{Kernel, LEGACY_DST_SIZE, output, string};
use crate::kernel::cmd::{DmuObjsetStats, ZfsCmd};
use crate::kernel::ioc::Ioc;

const DDS_FLAG_ENCRYPTED: u8 = 1 << 0;
const DDS_FLAG_HAS_ENCRYPTED: u8 = 1 << 7;
const DMU_OST_ZFS: u32 = 2;
const DMU_OST_ZVOL: u32 = 3;

bitflags::bitflags! {
    /// The parts of a dataset that a call asks for and that the kernel returned, as `statx` takes and returns a
    /// mask. The fixed statistics come with every answer. A part the dataset does not have, such as the creation
    /// properties of a volume, is missing from the mask that [`Objset::mask`] returns.
    #[derive(Copy, Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
    pub struct ObjsetMask: u32 {
        /// Want/got every property, in [`Objset::props`]. Without it the kernel returns the fixed statistics alone
        /// (`zc_simple`).
        const PROPS = 1 << 0;
        /// Want/got the properties a filesystem fixed when it was created, in [`Objset::zplprops`], with one more
        /// ioctl (`ZFS_IOC_OBJSET_ZPLPROPS`). Volumes and filesystems that are being received have none, and the
        /// ioctl is not sent for one whose statistics show it. A filesystem whose ZPL objects cannot be read, for which
        /// the kernel answers `EIO` or `ECKSUM`, has none either, as libzfs shows no value for them
        /// (`get_numeric_property`, `lib/libzfs/libzfs_dataset.c`). A filesystem that answers with none costs one
        /// more `ZFS_IOC_OBJSET_STATS`, to tell whether it is gone.
        const ZPLPROPS = 1 << 1;
        /// Want/got the properties the dataset received from a send stream, in [`Objset::recvd_props`], with one
        /// more ioctl (`ZFS_IOC_OBJSET_RECVD_PROPS`). A dataset that never received any has none, and costs one more
        /// `ZFS_IOC_OBJSET_STATS`, since the kernel answers so for a dataset that is gone too.
        const RECVD_PROPS = 1 << 2;
    }
}

/// The kind of object set, from `dmu_objset_type_t` (`include/sys/fs/zfs.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjsetType {
    /// A filesystem or a snapshot of one (`DMU_OST_ZFS`).
    Filesystem,
    /// A volume or a snapshot of one (`DMU_OST_ZVOL`).
    Volume,
    /// Another value of `dmu_objset_type_t`.
    Other(u32),
}

/// The fixed statistics of a dataset, from `dmu_objset_stats_t` (`include/sys/dmu.h`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ObjsetStats {
    /// The dataset's GUID.
    pub guid: u64,
    /// The transaction group the dataset was created in.
    pub creation_txg: u64,
    /// The kind of object set. A snapshot listed without [`ObjsetMask::PROPS`] has `Other(0)`, because the kernel
    /// reads its statistics without opening it (`zfs_ioc_snapshot_list_next`, `module/zfs/zfs_ioctl.c`).
    pub objset_type: ObjsetType,
    /// Whether the dataset is a snapshot.
    pub is_snapshot: bool,
    /// Whether the dataset is being received.
    pub inconsistent: bool,
    /// Whether the dataset was received from a redacted send stream.
    pub redacted: bool,
    /// The number of clones of a snapshot.
    pub num_clones: u64,
    /// The snapshot that a clone was created from.
    pub origin: Option<String>,
    /// Whether the dataset is encrypted. Only the TrueNAS fork reports it, in a field that upstream ZFS leaves as
    /// padding (`dsl_dataset_fast_stat`, `module/zfs/dsl_dataset.c`).
    pub encrypted: Option<bool>,
}

impl ObjsetStats {
    fn new(ioc: Ioc, raw: &DmuObjsetStats) -> Result<Self, Error> {
        let origin = string(ioc, &raw.dds_origin)?;
        Ok(Self {
            guid: raw.dds_guid,
            creation_txg: raw.dds_creation_txg,
            objset_type: match raw.dds_type {
                DMU_OST_ZFS => ObjsetType::Filesystem,
                DMU_OST_ZVOL => ObjsetType::Volume,
                other => ObjsetType::Other(other),
            },
            is_snapshot: raw.dds_is_snapshot != 0,
            inconsistent: raw.dds_inconsistent != 0,
            redacted: raw.dds_redacted != 0,
            num_clones: raw.dds_num_clones,
            origin: (!origin.is_empty()).then_some(origin),
            encrypted: (raw.dds_flags & DDS_FLAG_HAS_ENCRYPTED != 0).then_some(raw.dds_flags & DDS_FLAG_ENCRYPTED != 0),
        })
    }
}

/// A dataset with its fixed statistics and the parts of it that were asked for and that it has.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, PartialEq)]
pub struct Objset {
    /// The dataset's full name.
    pub name: String,
    /// The fixed statistics.
    pub stats: ObjsetStats,
    /// Each property as a nested list holding its `value` and, unless the value is a statistic, its `source`.
    /// `None` unless [`ObjsetMask::PROPS`] was asked for.
    pub props: Option<NvList>,
    /// The numbers `version`, `normalization`, `utf8only` and `casesensitivity`, which a filesystem fixed when it
    /// was created, and its default user, group and project quotas. `None` unless [`ObjsetMask::ZPLPROPS`] was
    /// asked for and the dataset has them.
    pub zplprops: Option<NvList>,
    /// The properties the dataset received, in the form of [`Objset::props`]. `None` unless
    /// [`ObjsetMask::RECVD_PROPS`] was asked for and the dataset received some.
    pub recvd_props: Option<NvList>,
}

impl Objset {
    /// The parts the kernel returned, which can be fewer than were asked for.
    pub fn mask(&self) -> ObjsetMask {
        let mut mask = ObjsetMask::empty();
        mask.set(ObjsetMask::PROPS, self.props.is_some());
        mask.set(ObjsetMask::ZPLPROPS, self.zplprops.is_some());
        mask.set(ObjsetMask::RECVD_PROPS, self.recvd_props.is_some());
        mask
    }
}

fn objset(
    kernel: &Kernel,
    ioc: Ioc,
    cmd: &ZfsCmd,
    want: ObjsetMask,
    dst: &mut Vec<u8>,
) -> Result<Option<Objset>, Error> {
    let name = string(ioc, &cmd.zc_name)?;
    let props = if want.contains(ObjsetMask::PROPS) {
        Some(output(ioc, cmd, dst)?)
    } else {
        None
    };
    let stats = &cmd.zc_objset_stats;
    let zplprops =
        if want.contains(ObjsetMask::ZPLPROPS) && stats.dds_type != DMU_OST_ZVOL && stats.dds_inconsistent == 0 {
            part(kernel, Ioc::ObjsetZplprops, &name, &[Errno::EIO, Errno::ECKSUM], dst)?
        } else {
            None
        };
    let recvd_props = if want.contains(ObjsetMask::RECVD_PROPS) {
        part(kernel, Ioc::ObjsetRecvdProps, &name, &[Errno::ENOTSUP], dst)?
    } else {
        None
    };
    let not_zpl = stats.dds_type != DMU_OST_ZFS || stats.dds_inconsistent != 0;
    let absent = (want.contains(ObjsetMask::ZPLPROPS) && zplprops.is_none() && !not_zpl)
        || (want.contains(ObjsetMask::RECVD_PROPS) && recvd_props.is_none());
    if absent && !still_there(kernel, &name, cmd.zc_objset_stats.dds_guid)? {
        return Ok(None);
    }
    Ok(Some(Objset {
        stats: ObjsetStats::new(ioc, &cmd.zc_objset_stats)?,
        name,
        props,
        zplprops,
        recvd_props,
    }))
}

/// `zfs_ioc_objset_zplprops` returns `ENOENT` for a volume and for a filesystem that is being received, and
/// `zfs_ioc_objset_recvd_props` returns `ENOTSUP` for a dataset that never received properties
/// (`module/zfs/zfs_ioctl.c`). Both also answer so for a dataset that does not exist (`dmu_objset_hold`,
/// `dsl_prop_get_hasrecvd`), and the second answers `ENOENT` for one destroyed while it reads.
fn part(kernel: &Kernel, ioc: Ioc, name: &str, absent: &[Errno], dst: &mut Vec<u8>) -> Result<Option<NvList>, Error> {
    let input = ZfsCmd::named(name)?;
    if dst.is_empty() {
        dst.resize(LEGACY_DST_SIZE, 0);
    }
    match kernel.call(ioc, &input, &[], dst) {
        Ok(out) => output(ioc, &out, dst).map(Some),
        Err(errno) if absent.contains(&errno) || errno == Errno::ENOENT => Ok(None),
        Err(errno) => Err(Error::from_errno(ioc, errno)),
    }
}

fn still_there(kernel: &Kernel, name: &str, guid: u64) -> Result<bool, Error> {
    let ioc = Ioc::ObjsetStats;
    let mut input = ZfsCmd::named(name)?;
    input.zc_simple = 1;
    match kernel.call(ioc, &input, &[], &mut Vec::new()) {
        Ok(out) => Ok(out.zc_objset_stats.dds_guid == guid),
        Err(Errno::ENOENT) => Ok(false),
        Err(errno) => Err(Error::from_errno(ioc, errno)),
    }
}

pub(crate) fn input(name: &str, want: ObjsetMask) -> Result<Box<ZfsCmd>, Error> {
    let mut cmd = ZfsCmd::named(name)?;
    cmd.zc_simple = u8::from(!want.contains(ObjsetMask::PROPS));
    Ok(cmd)
}

fn output_buffer(want: ObjsetMask) -> Vec<u8> {
    if want.contains(ObjsetMask::PROPS) {
        vec![0; LEGACY_DST_SIZE]
    } else {
        Vec::new()
    }
}

/// The children or snapshots of a dataset, one ioctl per item, from [`ZfsDevice::dataset_list`] and
/// [`ZfsDevice::snapshot_list`].
///
/// The kernel walks a ZAP with a cookie, so a dataset created or destroyed during the walk may or may not be
/// listed. One destroyed between its listing and the fetch of its ZPL or received properties is left out, as the
/// kernel leaves out one destroyed before it reads its statistics (`zfs_ioc_dataset_list_next`,
/// `module/zfs/zfs_ioctl.c`). After an error the list ends.
pub struct ObjsetList<'a> {
    dev: &'a ZfsDevice,
    ioc: Ioc,
    want: ObjsetMask,
    input: Option<Box<ZfsCmd>>,
    src: Vec<u8>,
    dst: Vec<u8>,
}

impl<'a> ObjsetList<'a> {
    pub(crate) fn new(
        dev: &'a ZfsDevice,
        ioc: Ioc,
        want: ObjsetMask,
        input: Option<Box<ZfsCmd>>,
        src: Vec<u8>,
    ) -> Self {
        Self {
            dev,
            ioc,
            want,
            input,
            src,
            dst: output_buffer(want),
        }
    }

    /// The ioctl that lists the items, `ZFS_IOC_DATASET_LIST_NEXT` or `ZFS_IOC_SNAPSHOT_LIST_NEXT`.
    pub fn ioc(&self) -> Ioc {
        self.ioc
    }
}

impl fmt::Debug for ObjsetList<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjsetList")
            .field("ioc", &self.ioc)
            .field("want", &self.want)
            .field("cookie", &self.input.as_ref().map(|input| input.zc_cookie))
            .finish_non_exhaustive()
    }
}

impl Iterator for ObjsetList<'_> {
    type Item = Result<Objset, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let input = self.input.as_mut()?;
            let item = match self.dev.kernel.call(self.ioc, input, &self.src, &mut self.dst) {
                Ok(out) => {
                    input.zc_cookie = out.zc_cookie;
                    objset(&self.dev.kernel, self.ioc, &out, self.want, &mut self.dst).transpose()
                }
                Err(Errno::ESRCH) => {
                    self.input = None;
                    return None;
                }
                Err(errno) => Some(Err(Error::from_errno(self.ioc, errno))),
            };
            match item {
                None => continue,
                Some(Err(e)) => {
                    self.input = None;
                    return Some(Err(e));
                }
                Some(Ok(objset)) => return Some(Ok(objset)),
            }
        }
    }
}

/// What [`ZfsDevice::objset_stats`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ObjsetStatsArgs<'a> {
    /// The dataset, snapshot or pool.
    pub name: &'a str,
    /// The parts wanted beyond the fixed statistics.
    pub want: ObjsetMask,
}

/// What [`ZfsDevice::dataset_list`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DatasetListArgs<'a> {
    /// The dataset or pool whose children are listed.
    pub parent: &'a str,
    /// The parts of each child wanted beyond the fixed statistics.
    pub want: ObjsetMask,
}

impl ZfsDevice {
    /// Returns a dataset's fixed statistics and the parts in `want` that it has (`ZFS_IOC_OBJSET_STATS`, then one
    /// ioctl for each of [`ObjsetMask::ZPLPROPS`] and [`ObjsetMask::RECVD_PROPS`]).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no dataset has the name, and with `EAGAIN` when its pool is suspended.
    pub fn objset_stats(&self, args: &ObjsetStatsArgs<'_>) -> Result<Objset, Error> {
        let ioc = Ioc::ObjsetStats;
        let input = input(args.name, args.want)?;
        let mut dst = output_buffer(args.want);
        let out = self.kernel.legacy(ioc, &input, &[], &mut dst)?;
        objset(&self.kernel, ioc, &out, args.want, &mut dst)?.ok_or(Error::Failed {
            ioc,
            errno: Errno::ENOENT,
        })
    }

    /// Lists the children of a dataset or pool with the parts in `want` that each has, leaving out hidden and
    /// temporary datasets, whose names hold `$` or `%` (`ZFS_IOC_DATASET_LIST_NEXT`, then the ioctls of
    /// [`ZfsDevice::objset_stats`] for each child). A parent that does not exist in an imported pool has no
    /// children.
    ///
    /// # Errors
    ///
    /// [`Error::BadName`] when the name does not fit the kernel's name buffer. The list's first item is
    /// [`Error::Failed`] with `ENOENT` for a parent in a pool that is not imported, which the kernel checks before
    /// it looks for the parent (`pool_status_check`, `module/zfs/zfs_ioctl.c`).
    pub fn dataset_list(&self, args: &DatasetListArgs<'_>) -> Result<ObjsetList<'_>, Error> {
        let input = input(args.parent, args.want)?;
        Ok(ObjsetList::new(
            self,
            Ioc::DatasetListNext,
            args.want,
            Some(input),
            Vec::new(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::testing::{fake, name, put_nvlist, set_name as put_name, zfs_source};

    pub(crate) fn stats(cmd: &mut ZfsCmd, guid: u64, origin: &str) {
        cmd.zc_objset_stats.dds_guid = guid;
        cmd.zc_objset_stats.dds_type = DMU_OST_ZFS;
        cmd.zc_objset_stats.dds_origin[..origin.len()].copy_from_slice(origin.as_bytes());
        cmd.zc_objset_stats.dds_flags = DDS_FLAG_HAS_ENCRYPTED;
    }

    fn props(guid: u64) -> NvList {
        let mut value = NvList::new();
        value.push("value", guid).unwrap();
        let mut list = NvList::new();
        list.push("guid", value).unwrap();
        list
    }

    fn children(parent: &str, want: ObjsetMask) -> DatasetListArgs<'_> {
        DatasetListArgs { parent, want }
    }

    #[test]
    fn a_list_moves_on_by_the_cookie_the_kernel_returns_and_ends_at_esrch() {
        let names = ["tank/a", "tank/b", "tank/c"];
        let dev = fake(move |ioc, cmd, _, dst| {
            assert_eq!((ioc, cmd.zc_simple), (Ioc::DatasetListNext, 0));
            let Some(child) = names.get(cmd.zc_cookie as usize) else {
                return Err(Errno::ESRCH);
            };
            put_name(cmd, child);
            stats(cmd, cmd.zc_cookie + 100, "");
            cmd.zc_cookie += 1;
            put_nvlist(cmd, dst, &props(cmd.zc_cookie + 99))
        });
        let list: Vec<Objset> = dev
            .dataset_list(&children("tank", ObjsetMask::PROPS))
            .unwrap()
            .take(names.len() + 1)
            .map(Result::unwrap)
            .collect();
        let got: Vec<&str> = list.iter().map(|objset| objset.name.as_str()).collect();
        assert_eq!(got, names);
        for (i, objset) in list.iter().enumerate() {
            assert_eq!(objset.stats.guid, 100 + i as u64);
            assert_eq!(objset.props, Some(props(100 + i as u64)));
            assert_eq!(objset.stats.encrypted, Some(false));
        }
    }

    #[test]
    fn a_child_destroyed_or_replaced_before_its_parts_are_read_is_left_out_and_one_without_them_is_not() {
        let names = ["tank/a", "tank/gone", "tank/swapped", "tank/vol", "tank/c"];
        let rechecked = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&rechecked);
        let dev = fake(move |ioc, cmd, _, dst| match (ioc, name(cmd).as_str()) {
            (Ioc::DatasetListNext, _) => {
                let Some(child) = names.get(cmd.zc_cookie as usize) else {
                    return Err(Errno::ESRCH);
                };
                put_name(cmd, child);
                stats(cmd, cmd.zc_cookie + 100, "");
                if *child == "tank/vol" {
                    cmd.zc_objset_stats.dds_type = DMU_OST_ZVOL;
                }
                cmd.zc_cookie += 1;
                put_nvlist(cmd, dst, &props(cmd.zc_cookie + 99))
            }
            (Ioc::ObjsetStats, child) => {
                seen.lock().unwrap().push(child.to_owned());
                let at = names.iter().position(|n| *n == child).unwrap();
                match child {
                    "tank/gone" => return Err(Errno::ENOENT),
                    "tank/swapped" => stats(cmd, 7, ""),
                    _ => stats(cmd, at as u64 + 100, ""),
                }
                Ok(())
            }
            (Ioc::ObjsetZplprops, "tank/gone" | "tank/swapped" | "tank/vol") => Err(Errno::ENOENT),
            (Ioc::ObjsetZplprops, _) => put_nvlist(cmd, dst, &props(1)),
            (Ioc::ObjsetRecvdProps, "tank/gone") => Err(Errno::ENOENT),
            (Ioc::ObjsetRecvdProps, _) => Err(Errno::ENOTSUP),
            _ => unreachable!("{ioc}"),
        });
        for (want, recheck) in [
            (ObjsetMask::ZPLPROPS, &["tank/gone", "tank/swapped"][..]),
            (ObjsetMask::RECVD_PROPS, &names[..]),
        ] {
            let got: Vec<String> = dev
                .dataset_list(&children("tank", ObjsetMask::PROPS | want))
                .unwrap()
                .map(|objset| objset.unwrap().name)
                .collect();
            assert_eq!(got, ["tank/a", "tank/vol", "tank/c"], "{want:?}");
            assert_eq!(std::mem::take(&mut *rechecked.lock().unwrap()), recheck, "{want:?}");
        }
        let reads = Arc::new(Mutex::new(0));
        let dev = fake(move |ioc, cmd, _, _| match ioc {
            Ioc::ObjsetStats => {
                let mut reads = reads.lock().unwrap();
                *reads += 1;
                if *reads > 1 {
                    return Err(Errno::ENOENT);
                }
                stats(cmd, 100, "");
                Ok(())
            }
            Ioc::ObjsetRecvdProps => Err(Errno::ENOTSUP),
            _ => unreachable!("{ioc}"),
        });
        let gone = dev.objset_stats(&ObjsetStatsArgs {
            name: "tank/gone",
            want: ObjsetMask::RECVD_PROPS,
        });
        assert_eq!(gone.unwrap_err().errno(), Some(Errno::ENOENT));
    }

    #[test]
    fn a_filesystem_whose_zpl_objects_cannot_be_read_is_read_without_them_as_libzfs_shows_them() {
        for errno in [Errno::EIO, Errno::ECKSUM] {
            let dev = fake(move |ioc, cmd, _, dst| match ioc {
                Ioc::ObjsetStats => {
                    stats(cmd, 100, "");
                    put_nvlist(cmd, dst, &props(100))
                }
                Ioc::ObjsetZplprops => Err(errno),
                _ => unreachable!("{ioc}"),
            });
            let read = dev
                .objset_stats(&ObjsetStatsArgs {
                    name: "tank/damaged",
                    want: ObjsetMask::PROPS | ObjsetMask::ZPLPROPS,
                })
                .unwrap();
            assert_eq!((read.mask(), read.zplprops), (ObjsetMask::PROPS, None), "{errno:?}");
        }
        let dev = fake(|ioc, cmd, _, _| match ioc {
            Ioc::ObjsetStats => {
                stats(cmd, 100, "");
                Ok(())
            }
            Ioc::ObjsetZplprops => Err(Errno::ENOMEM),
            _ => unreachable!("{ioc}"),
        });
        let failed = dev.objset_stats(&ObjsetStatsArgs {
            name: "tank/fs",
            want: ObjsetMask::ZPLPROPS,
        });
        assert_eq!(failed.unwrap_err().errno(), Some(Errno::ENOMEM));
    }

    #[test]
    fn a_list_that_fails_reports_the_error_once_and_ends() {
        let dev = fake(|_, _, _, _| Err(Errno::EIO));
        let mut list = dev.dataset_list(&children("tank/fs", ObjsetMask::empty())).unwrap();
        assert!(matches!(
            list.next(),
            Some(Err(Error::Failed { errno: Errno::EIO, .. }))
        ));
        assert!(list.next().is_none());
    }

    #[test]
    fn parts_a_dataset_does_not_have_are_missing_from_its_mask() {
        let answer = |zpl: Result<(), Errno>, recvd: Result<(), Errno>| {
            fake(move |ioc, cmd, _, dst| match ioc {
                Ioc::ObjsetStats => {
                    stats(cmd, 1, "");
                    put_nvlist(cmd, dst, &props(1))
                }
                Ioc::ObjsetZplprops => zpl.and_then(|()| put_nvlist(cmd, dst, &props(2))),
                Ioc::ObjsetRecvdProps => recvd.and_then(|()| put_nvlist(cmd, dst, &props(3))),
                _ => unreachable!("{ioc}"),
            })
        };
        let all = ObjsetMask::all();
        let get = |name, want| ObjsetStatsArgs { name, want };
        let full = answer(Ok(()), Ok(())).objset_stats(&get("tank/fs", all)).unwrap();
        assert_eq!(full.mask(), all);
        assert_eq!((full.zplprops, full.recvd_props), (Some(props(2)), Some(props(3))));
        let volume = answer(Err(Errno::ENOENT), Err(Errno::ENOTSUP))
            .objset_stats(&get("tank/vol", all))
            .unwrap();
        assert_eq!(volume.mask(), ObjsetMask::PROPS);
        assert_eq!((volume.zplprops, volume.recvd_props), (None, None));
        let failing = answer(Ok(()), Err(Errno::EIO)).objset_stats(&get("tank/fs", all));
        assert!(matches!(
            failing,
            Err(Error::Failed {
                ioc: Ioc::ObjsetRecvdProps,
                errno: Errno::EIO
            })
        ));
        let stats_only = answer(Err(Errno::EIO), Err(Errno::EIO))
            .objset_stats(&get("tank/fs", ObjsetMask::empty()))
            .unwrap();
        assert_eq!(stats_only.mask(), ObjsetMask::empty());
    }

    #[test]
    fn a_clone_reports_its_origin_and_an_encrypted_dataset_its_flag() {
        let dev = fake(|_, cmd, _, _| {
            stats(cmd, 1, "tank/fs@snap");
            cmd.zc_objset_stats.dds_flags |= DDS_FLAG_ENCRYPTED;
            Ok(())
        });
        let get = |name| ObjsetStatsArgs {
            name,
            want: ObjsetMask::empty(),
        };
        let objset = dev.objset_stats(&get("tank/clone")).unwrap();
        assert_eq!(objset.stats.origin.as_deref(), Some("tank/fs@snap"));
        assert_eq!(objset.stats.encrypted, Some(true));
        assert_eq!(objset.props, None);
        let upstream = fake(|_, cmd, _, _| {
            stats(cmd, 1, "");
            cmd.zc_objset_stats.dds_flags = 0;
            Ok(())
        });
        let objset = upstream.objset_stats(&get("tank/fs")).unwrap();
        assert_eq!((objset.stats.origin.as_deref(), objset.stats.encrypted), (None, None));
    }

    #[test]
    fn constants_match_the_zfs_tree() {
        let (Some(header), Some(dmu)) = (zfs_source("include/sys/fs/zfs.h"), zfs_source("include/sys/dmu.h")) else {
            return;
        };
        let flags = crate::testing::enum_body(&dmu, "typedef enum {", "} dmu_objset_flag_t;");
        for (name, flag) in [
            ("DDS_FLAG_ENCRYPTED", DDS_FLAG_ENCRYPTED),
            ("DDS_FLAG_HAS_ENCRYPTED", DDS_FLAG_HAS_ENCRYPTED),
        ] {
            let line = format!("{name} = (1<<{}),", flag.trailing_zeros());
            assert!(flags.lines().any(|l| l.trim() == line), "{line}");
        }
        for (name, value) in [("DMU_OST_ZFS,", DMU_OST_ZFS), ("DMU_OST_ZVOL,", DMU_OST_ZVOL)] {
            let body = crate::testing::enum_body(&header, "typedef enum dmu_objset_type {", "} dmu_objset_type_t;");
            let index = body
                .split_whitespace()
                .filter(|w| w.starts_with("DMU_OST_"))
                .position(|w| w == name);
            assert_eq!(index, Some(value as usize), "{name}");
        }
    }
}
