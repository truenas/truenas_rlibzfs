// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#[cfg(test)]
use super::PropAttr::Onetime;
use super::PropAttr::{Default, Readonly};
use super::PropertyType::{Index, Number, String};
use super::values::{FAILMODE, ON_OFF};
use super::{PropDesc, ZfsTypes as T};

properties! {
    /// A pool property, in the order of `zpool_prop_t` (`include/sys/fs/zfs.h`), but for those that `zpool get all`
    /// hides, which are left out.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    #[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
    pub enum PoolProp in TABLE {
        Size => PropDesc::new("size", Number, 0, None, Readonly, T::POOL, true, &[]),
        Capacity => PropDesc::new("capacity", Number, 0, None, Readonly, T::POOL, true, &[]),
        Altroot => PropDesc::new("altroot", String, 0, None, Default, T::POOL, true, &[]),
        Health => PropDesc::new("health", Number, 0, None, Readonly, T::POOL, true, &[]),
        Guid => PropDesc::new("guid", Number, 0, None, Readonly, T::POOL, true, &[]),
        Version => PropDesc::new("version", Number, 5000, None, Default, T::POOL, true, &[]),
        Bootfs => PropDesc::new("bootfs", String, 0, None, Default, T::POOL, true, &[]),
        Delegation => PropDesc::new("delegation", Index, 1, None, Default, T::POOL, true, ON_OFF),
        Autoreplace => PropDesc::new("autoreplace", Index, 0, None, Default, T::POOL, true, ON_OFF),
        Cachefile => PropDesc::new("cachefile", String, 0, None, Default, T::POOL, true, &[]),
        Failuremode => PropDesc::new("failmode", Index, 0, None, Default, T::POOL, true, FAILMODE),
        Listsnaps => PropDesc::new("listsnapshots", Index, 0, None, Default, T::POOL, true, ON_OFF),
        Autoexpand => PropDesc::new("autoexpand", Index, 0, None, Default, T::POOL, true, ON_OFF),
        Dedupratio => PropDesc::new("dedupratio", Number, 0, None, Readonly, T::POOL, true, &[]),
        Free => PropDesc::new("free", Number, 0, None, Readonly, T::POOL, true, &[]),
        Allocated => PropDesc::new("allocated", Number, 0, None, Readonly, T::POOL, true, &[]),
        Readonly => PropDesc::new("readonly", Index, 0, None, Default, T::POOL, true, ON_OFF),
        Ashift => PropDesc::new("ashift", Number, 0, None, Default, T::POOL, true, &[]),
        Comment => PropDesc::new("comment", String, 0, None, Default, T::POOL, true, &[]),
        Expandsz => PropDesc::new("expandsize", Number, 0, None, Readonly, T::POOL, true, &[]),
        Freeing => PropDesc::new("freeing", Number, 0, None, Readonly, T::POOL, true, &[]),
        Fragmentation => PropDesc::new("fragmentation", Number, 0, None, Readonly, T::POOL, true, &[]),
        Leaked => PropDesc::new("leaked", Number, 0, None, Readonly, T::POOL, true, &[]),
        Multihost => PropDesc::new("multihost", Index, 0, None, Default, T::POOL, true, ON_OFF),
        Checkpoint => PropDesc::new("checkpoint", Number, 0, None, Readonly, T::POOL, true, &[]),
        LoadGuid => PropDesc::new("load_guid", Number, 0, None, Readonly, T::POOL, true, &[]),
        Autotrim => PropDesc::new("autotrim", Index, 0, None, Default, T::POOL, true, ON_OFF),
        Compatibility => PropDesc::new("compatibility", String, 0, Some("off"), Default, T::POOL, true, &[]),
        Bcloneused => PropDesc::new("bcloneused", Number, 0, None, Readonly, T::POOL, true, &[]),
        Bclonesaved => PropDesc::new("bclonesaved", Number, 0, None, Readonly, T::POOL, true, &[]),
        Bcloneratio => PropDesc::new("bcloneratio", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupTableSize => PropDesc::new("dedup_table_size", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupTableQuota => PropDesc::new(
            "dedup_table_quota",
            Number,
            18446744073709551615,
            None,
            Default,
            T::POOL,
            true,
            &[],
        ),
        LastScrubbedTxg => PropDesc::new("last_scrubbed_txg", Number, 0, None, Readonly, T::POOL, true, &[]),
        Dedupused => PropDesc::new("dedupused", Number, 0, None, Readonly, T::POOL, true, &[]),
        Dedupsaved => PropDesc::new("dedupsaved", Number, 0, None, Readonly, T::POOL, true, &[]),
        Available => PropDesc::new("available", Number, 0, None, Readonly, T::POOL, true, &[]),
        Usable => PropDesc::new("usable", Number, 0, None, Readonly, T::POOL, true, &[]),
        Used => PropDesc::new("used", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalSize => PropDesc::new("class_normal_size", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalCapacity => PropDesc::new("class_normal_capacity", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalFree => PropDesc::new("class_normal_free", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalAllocated => PropDesc::new("class_normal_allocated", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalAvailable => PropDesc::new("class_normal_available", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalUsable => PropDesc::new("class_normal_usable", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalUsed => PropDesc::new("class_normal_used", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalExpandsz => PropDesc::new("class_normal_expandsize", Number, 0, None, Readonly, T::POOL, true, &[]),
        NormalFragmentation => PropDesc::new(
            "class_normal_fragmentation",
            Number,
            0,
            None,
            Readonly,
            T::POOL,
            true,
            &[],
        ),
        SpecialSize => PropDesc::new("class_special_size", Number, 0, None, Readonly, T::POOL, true, &[]),
        SpecialCapacity => PropDesc::new("class_special_capacity", Number, 0, None, Readonly, T::POOL, true, &[]),
        SpecialFree => PropDesc::new("class_special_free", Number, 0, None, Readonly, T::POOL, true, &[]),
        SpecialAllocated => PropDesc::new("class_special_allocated", Number, 0, None, Readonly, T::POOL, true, &[]),
        SpecialAvailable => PropDesc::new("class_special_available", Number, 0, None, Readonly, T::POOL, true, &[]),
        SpecialUsable => PropDesc::new("class_special_usable", Number, 0, None, Readonly, T::POOL, true, &[]),
        SpecialUsed => PropDesc::new("class_special_used", Number, 0, None, Readonly, T::POOL, true, &[]),
        SpecialExpandsz => PropDesc::new("class_special_expandsize", Number, 0, None, Readonly, T::POOL, true, &[]),
        SpecialFragmentation => PropDesc::new(
            "class_special_fragmentation",
            Number,
            0,
            None,
            Readonly,
            T::POOL,
            true,
            &[],
        ),
        DedupSize => PropDesc::new("class_dedup_size", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupCapacity => PropDesc::new("class_dedup_capacity", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupFree => PropDesc::new("class_dedup_free", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupAllocated => PropDesc::new("class_dedup_allocated", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupAvailable => PropDesc::new("class_dedup_available", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupUsable => PropDesc::new("class_dedup_usable", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupUsed => PropDesc::new("class_dedup_used", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupExpandsz => PropDesc::new("class_dedup_expandsize", Number, 0, None, Readonly, T::POOL, true, &[]),
        DedupFragmentation => PropDesc::new("class_dedup_fragmentation", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogSize => PropDesc::new("class_log_size", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogCapacity => PropDesc::new("class_log_capacity", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogFree => PropDesc::new("class_log_free", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogAllocated => PropDesc::new("class_log_allocated", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogAvailable => PropDesc::new("class_log_available", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogUsable => PropDesc::new("class_log_usable", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogUsed => PropDesc::new("class_log_used", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogExpandsz => PropDesc::new("class_log_expandsize", Number, 0, None, Readonly, T::POOL, true, &[]),
        LogFragmentation => PropDesc::new("class_log_fragmentation", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogSize => PropDesc::new("class_elog_size", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogCapacity => PropDesc::new("class_elog_capacity", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogFree => PropDesc::new("class_elog_free", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogAllocated => PropDesc::new("class_elog_allocated", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogAvailable => PropDesc::new("class_elog_available", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogUsable => PropDesc::new("class_elog_usable", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogUsed => PropDesc::new("class_elog_used", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogExpandsz => PropDesc::new("class_elog_expandsize", Number, 0, None, Readonly, T::POOL, true, &[]),
        ElogFragmentation => PropDesc::new("class_elog_fragmentation", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogSize => PropDesc::new("class_special_elog_size", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogCapacity => PropDesc::new("class_special_elog_capacity", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogFree => PropDesc::new("class_special_elog_free", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogAllocated => PropDesc::new("class_special_elog_allocated", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogAvailable => PropDesc::new("class_special_elog_available", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogUsable => PropDesc::new("class_special_elog_usable", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogUsed => PropDesc::new("class_special_elog_used", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogExpandsz => PropDesc::new("class_special_elog_expandsize", Number, 0, None, Readonly, T::POOL, true, &[]),
        SelogFragmentation => PropDesc::new(
            "class_special_elog_fragmentation",
            Number,
            0,
            None,
            Readonly,
            T::POOL,
            true,
            &[],
        ),
    }
}

impl PoolProp {
    /// The bits of the read-only properties when `readonly` is set, and of those neither read-only nor set only at
    /// creation when it is not, as `zpool_prop_readonly` and `zpool_prop_setonce` sort them
    /// (`module/zcommon/zpool_prop.c`).
    pub(crate) const fn select(readonly: bool) -> u128 {
        let mut bits = 0;
        let mut i = 0;
        while i < TABLE.len() {
            let attr = TABLE[i].attr;
            let picked = if readonly {
                matches!(attr, Readonly)
            } else {
                !matches!(attr, Readonly | super::PropAttr::Onetime)
            };
            if picked {
                bits |= 1 << i;
            }
            i += 1;
        }
        bits
    }

    pub(crate) const fn class_space() -> u128 {
        let mut bits = 0;
        let mut i = Self::NormalSize as u32;
        while i <= Self::SelogFragmentation as u32 {
            bits |= 1 << i;
            i += 1;
        }
        bits
    }
}

#[cfg(test)]
pub(crate) static HIDDEN: [(usize, PropDesc); 6] = [
    (0, PropDesc::new("name", String, 0, None, Readonly, T::POOL, false, &[])),
    (
        14,
        PropDesc::new("dedupditto", Number, 0, None, Default, T::POOL, false, &[]),
    ),
    (
        25,
        PropDesc::new("maxblocksize", Number, 0, None, Readonly, T::POOL, false, &[]),
    ),
    (
        26,
        PropDesc::new("tname", String, 0, None, Onetime, T::POOL, false, &[]),
    ),
    (
        27,
        PropDesc::new("maxdnodesize", Number, 0, None, Readonly, T::POOL, false, &[]),
    ),
    (
        38,
        PropDesc::new("dedupcached", Number, 0, None, Readonly, T::POOL, false, &[]),
    ),
];
