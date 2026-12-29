// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

pub(crate) mod bookmark;
pub(crate) mod create;
pub(crate) mod holds;
pub(crate) mod rollback;

use truenas_nvpair::NvList;

use crate::dataset::{ObjsetList, ObjsetMask, input};
use crate::device::ZfsDevice;
use crate::error::Error;
use crate::kernel::call::{pack, push_name, set_value};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;

const SNAP_ITER_MIN_TXG: &str = "snap_iter_min_txg";
const SNAP_ITER_MAX_TXG: &str = "snap_iter_max_txg";

/// What [`ZfsDevice::snapshot_list`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnapshotListArgs<'a> {
    /// The filesystem or volume whose snapshots are listed.
    pub dataset: &'a str,
    /// The parts of each snapshot wanted beyond the fixed statistics.
    pub want: ObjsetMask,
    /// The first transaction group whose snapshots are listed, or none for no lower bound.
    pub min_txg: Option<u64>,
    /// The last transaction group whose snapshots are listed, or none for no upper bound.
    pub max_txg: Option<u64>,
}

/// Space in bytes: as allocated, and the data's size after and before compression.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Space {
    /// The space allocated, as `used` and `written` count it.
    pub used: u64,
    /// The size of the data as stored, after compression.
    pub compressed: u64,
    /// The size of the data before compression.
    pub uncompressed: u64,
}

impl ZfsDevice {
    /// Lists the snapshots of a dataset that were created in the transaction groups from
    /// [`SnapshotListArgs::min_txg`] to [`SnapshotListArgs::max_txg`], with the parts in `want` that each has
    /// (`ZFS_IOC_SNAPSHOT_LIST_NEXT`, then the ioctls of [`ZfsDevice::objset_stats`] for each snapshot). A dataset
    /// that does not exist in an imported pool has no snapshots. The kernel ends the list with `EINTR` when a signal
    /// arrives.
    ///
    /// # Errors
    ///
    /// [`Error::BadName`] when the name does not fit the kernel's name buffer. The list's first item is
    /// [`Error::Failed`] with `ENOENT` for a dataset in a pool that is not imported, which the kernel checks before
    /// it looks for the dataset (`pool_status_check`, `module/zfs/zfs_ioctl.c`).
    pub fn snapshot_list(&self, args: &SnapshotListArgs<'_>) -> Result<ObjsetList<'_>, Error> {
        let ioc = Ioc::SnapshotListNext;
        let input = input(args.dataset, args.want)?;
        let min = args.min_txg.unwrap_or(0);
        let max = args.max_txg.unwrap_or(u64::MAX);
        if min > max || max == 0 {
            return Ok(ObjsetList::new(self, ioc, args.want, None, Vec::new()));
        }
        let mut list = NvList::new();
        if min != 0 {
            list.push(SNAP_ITER_MIN_TXG, min).expect("a short name");
        }
        if max != u64::MAX {
            list.push(SNAP_ITER_MAX_TXG, max).expect("a short name");
        }
        let src = if list.is_empty() { Vec::new() } else { pack(ioc, &list)? };
        Ok(ObjsetList::new(self, ioc, args.want, Some(input), src))
    }

    /// The user holds on a snapshot, each tag with the time it was placed in seconds since the epoch
    /// (`ZFS_IOC_GET_HOLDS`). A filesystem or volume has none (`dsl_dataset_get_holds`, `module/zfs/dsl_userhold.c`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when no dataset has the name.
    pub fn snapshot_holds(&self, snapshot: &str) -> Result<NvList, Error> {
        self.kernel.new_style(Ioc::GetHolds, snapshot, &NvList::new())
    }

    /// The space written to a dataset or snapshot since an older snapshot or a bookmark of it, `since`, which is
    /// what the `written@SNAPSHOT` and `written#BOOKMARK` properties show (`ZFS_IOC_SPACE_WRITTEN`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when the dataset, or the snapshot `since` or the dataset of the bookmark
    /// `since`, does not exist, with `EINVAL` when `since` is not an older snapshot of the dataset or of its origins
    /// (`dsl_dataset_space_written`, `module/zfs/dsl_dataset.c`), with `ESRCH` for a bookmark that does not exist,
    /// `EXDEV` for one that marks no earlier point of the dataset (`dsl_bookmark_lookup`,
    /// `module/zfs/dsl_bookmark.c`), and `ENOTSUP` for one that did not record the space its snapshot referenced.
    pub fn space_written_since(&self, dataset: &str, since: &str) -> Result<Space, Error> {
        let ioc = Ioc::SpaceWritten;
        let mut input = ZfsCmd::named(dataset)?;
        set_value(&mut input, since)?;
        let out = self.legacy(ioc, &input, &[])?;
        Ok(Space {
            used: out.zc_cookie,
            compressed: out.zc_objset_type,
            uncompressed: out.zc_perm_action,
        })
    }

    /// The space that destroying the snapshots from `first` to `last` of one dataset would free
    /// (`ZFS_IOC_SPACE_SNAPS`).
    ///
    /// # Errors
    ///
    /// [`Error::Failed`] with `ENOENT` when either does not exist, and with `EINVAL` when one is not a snapshot or
    /// `first` is not an older snapshot of the same dataset (`dsl_dataset_space_wouldfree`).
    pub fn space_freed_by_destroying(&self, first: &str, last: &str) -> Result<Space, Error> {
        let ioc = Ioc::SpaceSnaps;
        let mut args = NvList::new();
        push_name(&mut args, "firstsnap", first)?;
        let list = self.kernel.new_style(ioc, last, &args)?;
        let get = |name: &str| {
            list.lookup::<u64>(name).map_err(|_| Error::BadReply {
                ioc,
                what: "a space without its three sizes",
            })
        };
        Ok(Space {
            used: get("used")?,
            compressed: get("compressed")?,
            uncompressed: get("uncompressed")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use truenas_nvpair::NvValue;

    use super::*;
    use crate::error::Errno;
    use crate::testing::{fake, name, put_nvlist, value, zfs_define};

    #[test]
    fn a_txg_range_reaches_the_kernel_as_its_inclusive_bounds() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let seen = sent.clone();
        let dev = fake(move |_, cmd, src, _| {
            assert_eq!(cmd.zc_simple, 1);
            let args = (!src.is_empty()).then(|| NvList::unpack(src).unwrap());
            let bound = |name| args.as_ref().and_then(|a| a.lookup::<u64>(name).ok());
            seen.lock()
                .unwrap()
                .push((bound(SNAP_ITER_MIN_TXG), bound(SNAP_ITER_MAX_TXG)));
            Err(Errno::ESRCH)
        });
        let run = |min_txg, max_txg| {
            let args = SnapshotListArgs {
                dataset: "tank/fs",
                min_txg,
                max_txg,
                ..Default::default()
            };
            assert_eq!(dev.snapshot_list(&args).unwrap().count(), 0);
        };
        run(None, None);
        run(Some(5), Some(9));
        run(Some(5), None);
        run(Some(0), Some(u64::MAX));
        run(None, Some(0));
        run(Some(9), Some(5));
        assert_eq!(
            *sent.lock().unwrap(),
            [(None, None), (Some(5), Some(9)), (Some(5), None), (None, None)]
        );
    }

    #[test]
    fn written_reads_the_three_sizes_from_the_fields_the_kernel_puts_them_in() {
        let dev = fake(|ioc, cmd, _, _| {
            assert_eq!(ioc, Ioc::SpaceWritten);
            assert_eq!(name(cmd), "tank/fs");
            assert_eq!(value(cmd), "tank/fs#mark");
            cmd.zc_cookie = 100;
            cmd.zc_objset_type = 60;
            cmd.zc_perm_action = 150;
            Ok(())
        });
        assert_eq!(
            dev.space_written_since("tank/fs", "tank/fs#mark").unwrap(),
            Space {
                used: 100,
                compressed: 60,
                uncompressed: 150
            }
        );
    }

    #[test]
    fn space_freed_names_the_last_snapshot_and_sends_the_first() {
        let dev = fake(|ioc, cmd, src, dst| {
            assert_eq!(ioc, Ioc::SpaceSnaps);
            assert_eq!(name(cmd), "tank/fs@b");
            let args = NvList::unpack(src).unwrap();
            assert_eq!(
                args.lookup::<&std::ffi::CStr>("firstsnap").unwrap().to_bytes(),
                b"tank/fs@a"
            );
            let mut out = NvList::new();
            for (name, n) in [("used", 100u64), ("compressed", 60), ("uncompressed", 150)] {
                out.push(name, NvValue::Uint64(n)).unwrap();
            }
            put_nvlist(cmd, dst, &out)
        });
        assert_eq!(
            dev.space_freed_by_destroying("tank/fs@a", "tank/fs@b").unwrap(),
            Space {
                used: 100,
                compressed: 60,
                uncompressed: 150
            }
        );
    }

    #[test]
    fn constants_match_the_zfs_tree() {
        for (name, value) in [
            ("SNAP_ITER_MIN_TXG", SNAP_ITER_MIN_TXG),
            ("SNAP_ITER_MAX_TXG", SNAP_ITER_MAX_TXG),
        ] {
            if let Some(define) = zfs_define(name) {
                assert_eq!(define, value, "{name}");
            }
        }
    }
}
