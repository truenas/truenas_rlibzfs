// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::PropAttr::{Default, Readonly};
use super::PropertyType::{Index, Number, String};
use super::values::{ALLOC_BIAS, ALLOCATING, ON_OFF, SCHEDULER};
use super::{PropDesc, ZfsTypes as T};

properties! {
    /// A vdev property, in the order of `vdev_prop_t` (`include/sys/fs/zfs.h`), but for `name`, which `zpool get all`
    /// hides.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    #[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
    pub enum VdevProp in TABLE {
        Capacity => PropDesc::new("capacity", Number, 0, None, Readonly, T::VDEV, true, &[]),
        State => PropDesc::new("state", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Guid => PropDesc::new("guid", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Asize => PropDesc::new("asize", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Psize => PropDesc::new("psize", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Ashift => PropDesc::new("ashift", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Size => PropDesc::new("size", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Free => PropDesc::new("free", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Allocated => PropDesc::new("allocated", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Comment => PropDesc::new("comment", String, 0, None, Default, T::VDEV, true, &[]),
        Expandsz => PropDesc::new("expandsize", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Fragmentation => PropDesc::new("fragmentation", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Bootsize => PropDesc::new("bootsize", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Parity => PropDesc::new("parity", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Path => PropDesc::new("path", String, 0, None, Default, T::VDEV, true, &[]),
        Devid => PropDesc::new("devid", String, 0, None, Readonly, T::VDEV, true, &[]),
        PhysPath => PropDesc::new("physpath", String, 0, None, Readonly, T::VDEV, true, &[]),
        EncPath => PropDesc::new("encpath", String, 0, None, Readonly, T::VDEV, true, &[]),
        Fru => PropDesc::new("fru", String, 0, None, Readonly, T::VDEV, true, &[]),
        Parent => PropDesc::new("parent", String, 0, None, Readonly, T::VDEV, true, &[]),
        Children => PropDesc::new("children", String, 0, None, Readonly, T::VDEV, true, &[]),
        Numchildren => PropDesc::new("numchildren", Number, 0, None, Readonly, T::VDEV, true, &[]),
        ReadErrors => PropDesc::new("read_errors", Number, 0, None, Readonly, T::VDEV, true, &[]),
        WriteErrors => PropDesc::new("write_errors", Number, 0, None, Readonly, T::VDEV, true, &[]),
        ChecksumErrors => PropDesc::new("checksum_errors", Number, 0, None, Readonly, T::VDEV, true, &[]),
        InitializeErrors => PropDesc::new("initialize_errors", Number, 0, None, Readonly, T::VDEV, true, &[]),
        OpsNull => PropDesc::new("null_ops", Number, 0, None, Readonly, T::VDEV, true, &[]),
        OpsRead => PropDesc::new("read_ops", Number, 0, None, Readonly, T::VDEV, true, &[]),
        OpsWrite => PropDesc::new("write_ops", Number, 0, None, Readonly, T::VDEV, true, &[]),
        OpsFree => PropDesc::new("free_ops", Number, 0, None, Readonly, T::VDEV, true, &[]),
        OpsClaim => PropDesc::new("claim_ops", Number, 0, None, Readonly, T::VDEV, true, &[]),
        OpsTrim => PropDesc::new("trim_ops", Number, 0, None, Readonly, T::VDEV, true, &[]),
        BytesNull => PropDesc::new("null_bytes", Number, 0, None, Readonly, T::VDEV, true, &[]),
        BytesRead => PropDesc::new("read_bytes", Number, 0, None, Readonly, T::VDEV, true, &[]),
        BytesWrite => PropDesc::new("write_bytes", Number, 0, None, Readonly, T::VDEV, true, &[]),
        BytesFree => PropDesc::new("free_bytes", Number, 0, None, Readonly, T::VDEV, true, &[]),
        BytesClaim => PropDesc::new("claim_bytes", Number, 0, None, Readonly, T::VDEV, true, &[]),
        BytesTrim => PropDesc::new("trim_bytes", Number, 0, None, Readonly, T::VDEV, true, &[]),
        Removing => PropDesc::new("removing", Index, 0, None, Readonly, T::VDEV, true, ON_OFF),
        Allocating => PropDesc::new("allocating", Index, 1, None, Default, T::VDEV, true, ALLOCATING),
        Failfast => PropDesc::new("failfast", Index, 1, None, Default, T::VDEV, true, ON_OFF),
        ChecksumN => PropDesc::new("checksum_n", Number, 18446744073709551615, None, Default, T::VDEV, true, &[]),
        ChecksumT => PropDesc::new("checksum_t", Number, 18446744073709551615, None, Default, T::VDEV, true, &[]),
        IoN => PropDesc::new("io_n", Number, 18446744073709551615, None, Default, T::VDEV, true, &[]),
        IoT => PropDesc::new("io_t", Number, 18446744073709551615, None, Default, T::VDEV, true, &[]),
        RaidzExpanding => PropDesc::new("raidz_expanding", Index, 0, None, Readonly, T::VDEV, true, ON_OFF),
        SlowIoN => PropDesc::new("slow_io_n", Number, 18446744073709551615, None, Default, T::VDEV, true, &[]),
        SlowIoT => PropDesc::new("slow_io_t", Number, 18446744073709551615, None, Default, T::VDEV, true, &[]),
        TrimSupport => PropDesc::new("trim_support", Index, 0, None, Readonly, T::VDEV, true, ON_OFF),
        TrimErrors => PropDesc::new("trim_errors", Number, 0, None, Readonly, T::VDEV, true, &[]),
        SlowIos => PropDesc::new("slow_ios", Number, 0, None, Readonly, T::VDEV, true, &[]),
        SitOut => PropDesc::new("sit_out", Index, 0, None, Default, T::VDEV, true, ON_OFF),
        Autosit => PropDesc::new("autosit", Index, 0, None, Default, T::VDEV, true, ON_OFF),
        SlowIoEvents => PropDesc::new("slow_io_events", Index, 1, None, Default, T::VDEV, true, ON_OFF),
        Scheduler => PropDesc::new("scheduler", Index, 0, None, Default, T::VDEV, true, SCHEDULER),
        AllocBias => PropDesc::new("alloc_bias", Index, 0, None, Default, T::VDEV, true, ALLOC_BIAS),
        Rotational => PropDesc::new("rotational", Index, 0, None, Readonly, T::VDEV, true, ON_OFF),
    }
}

#[cfg(test)]
pub(crate) static HIDDEN: [(usize, PropDesc); 1] =
    [(0, PropDesc::new("name", String, 0, None, Readonly, T::VDEV, false, &[]))];
