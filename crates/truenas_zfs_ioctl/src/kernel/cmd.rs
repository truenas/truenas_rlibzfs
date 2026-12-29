// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
#![cfg_attr(not(any(test, feature = "__testing")), allow(unreachable_pub))]
#![allow(missing_docs, missing_debug_implementations)]

use std::mem::{offset_of, size_of};

pub(crate) const MAXPATHLEN: usize = 4096;
pub(crate) const MAXNAMELEN: usize = 256;

/// `dmu_objset_stats_t` (`include/sys/dmu.h`).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DmuObjsetStats {
    pub dds_num_clones: u64,
    pub dds_creation_txg: u64,
    pub dds_guid: u64,
    pub dds_type: u32,
    pub dds_is_snapshot: u8,
    pub dds_inconsistent: u8,
    pub dds_redacted: u8,
    pub dds_origin: [u8; MAXNAMELEN],
    pub dds_flags: u8,
}

/// `zfs_cmd_t` (`include/sys/zfs_ioctl.h`).
#[repr(C)]
#[derive(Clone)]
#[allow(dead_code)]
pub struct ZfsCmd {
    pub zc_name: [u8; MAXPATHLEN],
    pub zc_nvlist_src: u64,
    pub zc_nvlist_src_size: u64,
    pub zc_nvlist_dst: u64,
    pub zc_nvlist_dst_size: u64,
    pub zc_nvlist_dst_filled: u32,
    pub zc_pad2: i32,
    pub zc_history: u64,
    pub zc_value: [u8; MAXPATHLEN * 2],
    pub zc_string: [u8; MAXNAMELEN],
    pub zc_guid: u64,
    pub zc_nvlist_conf: u64,
    pub zc_nvlist_conf_size: u64,
    pub zc_cookie: u64,
    pub zc_objset_type: u64,
    pub zc_perm_action: u64,
    pub zc_history_len: u64,
    pub zc_history_offset: u64,
    pub zc_obj: u64,
    pub zc_iflags: u64,
    pub zc_share: [u64; 4],
    pub zc_objset_stats: DmuObjsetStats,
    pub zc_begin_record: [u64; 38],
    pub zc_inject_record: [u64; 46],
    pub zc_cleanup_fd: i32,
    pub zc_simple: u8,
    pub zc_pad: [u8; 3],
    pub zc_sendobj: u64,
    pub zc_fromobj: u64,
    pub zc_createtxg: u64,
    pub zc_stat: [u64; 5],
    pub zc_zoneid: u64,
}

impl ZfsCmd {
    /// A structure of zeros.
    pub fn new() -> Box<Self> {
        Box::new(Self {
            zc_name: [0; MAXPATHLEN],
            zc_nvlist_src: 0,
            zc_nvlist_src_size: 0,
            zc_nvlist_dst: 0,
            zc_nvlist_dst_size: 0,
            zc_nvlist_dst_filled: 0,
            zc_pad2: 0,
            zc_history: 0,
            zc_value: [0; MAXPATHLEN * 2],
            zc_string: [0; MAXNAMELEN],
            zc_guid: 0,
            zc_nvlist_conf: 0,
            zc_nvlist_conf_size: 0,
            zc_cookie: 0,
            zc_objset_type: 0,
            zc_perm_action: 0,
            zc_history_len: 0,
            zc_history_offset: 0,
            zc_obj: 0,
            zc_iflags: 0,
            zc_share: [0; 4],
            zc_objset_stats: DmuObjsetStats {
                dds_num_clones: 0,
                dds_creation_txg: 0,
                dds_guid: 0,
                dds_type: 0,
                dds_is_snapshot: 0,
                dds_inconsistent: 0,
                dds_redacted: 0,
                dds_origin: [0; MAXNAMELEN],
                dds_flags: 0,
            },
            zc_begin_record: [0; 38],
            zc_inject_record: [0; 46],
            zc_cleanup_fd: 0,
            zc_simple: 0,
            zc_pad: [0; 3],
            zc_sendobj: 0,
            zc_fromobj: 0,
            zc_createtxg: 0,
            zc_stat: [0; 5],
            zc_zoneid: 0,
        })
    }
}

/// Where `zc_defer_destroy` is in the union with `zc_inject_record` (`include/sys/zfs_ioctl.h`).
const DEFER_DESTROY: usize = 352;
const FLAGS: usize = DEFER_DESTROY + 4;

impl ZfsCmd {
    pub(crate) fn set_defer_destroy(&mut self, defer: bool) {
        self.set_union_word(DEFER_DESTROY, u32::from(defer));
    }

    #[cfg(test)]
    pub(crate) fn defer_destroy(&self) -> u32 {
        self.union_word(DEFER_DESTROY)
    }

    pub(crate) fn set_flags(&mut self, flags: u32) {
        self.set_union_word(FLAGS, flags);
    }

    #[cfg(any(test, feature = "__testing"))]
    pub(crate) fn flags(&self) -> u32 {
        self.union_word(FLAGS)
    }

    fn set_union_word(&mut self, at: usize, value: u32) {
        let word = &mut self.zc_inject_record[at / 8];
        let mut bytes = word.to_ne_bytes();
        bytes[at % 8..][..4].copy_from_slice(&value.to_ne_bytes());
        *word = u64::from_ne_bytes(bytes);
    }

    #[cfg(any(test, feature = "__testing"))]
    fn union_word(&self, at: usize) -> u32 {
        let bytes = self.zc_inject_record[at / 8].to_ne_bytes();
        u32::from_ne_bytes(bytes[at % 8..][..4].try_into().unwrap())
    }
}

const _: () = {
    assert!(size_of::<ZfsCmd>() == MAXPATHLEN * 3 + MAXNAMELEN + 1200);
    assert!(offset_of!(ZfsCmd, zc_nvlist_src) == 4096);
    assert!(offset_of!(ZfsCmd, zc_nvlist_src_size) == 4104);
    assert!(offset_of!(ZfsCmd, zc_nvlist_dst) == 4112);
    assert!(offset_of!(ZfsCmd, zc_nvlist_dst_size) == 4120);
    assert!(offset_of!(ZfsCmd, zc_nvlist_dst_filled) == 4128);
    assert!(offset_of!(ZfsCmd, zc_pad2) == 4132);
    assert!(offset_of!(ZfsCmd, zc_history) == 4136);
    assert!(offset_of!(ZfsCmd, zc_value) == 4144);
    assert!(offset_of!(ZfsCmd, zc_string) == 12336);
    assert!(offset_of!(ZfsCmd, zc_guid) == 12592);
    assert!(offset_of!(ZfsCmd, zc_nvlist_conf) == 12600);
    assert!(offset_of!(ZfsCmd, zc_nvlist_conf_size) == 12608);
    assert!(offset_of!(ZfsCmd, zc_cookie) == 12616);
    assert!(offset_of!(ZfsCmd, zc_objset_type) == 12624);
    assert!(offset_of!(ZfsCmd, zc_perm_action) == 12632);
    assert!(offset_of!(ZfsCmd, zc_history_len) == 12640);
    assert!(offset_of!(ZfsCmd, zc_history_offset) == 12648);
    assert!(offset_of!(ZfsCmd, zc_obj) == 12656);
    assert!(offset_of!(ZfsCmd, zc_iflags) == 12664);
    assert!(offset_of!(ZfsCmd, zc_share) == 12672);
    assert!(offset_of!(ZfsCmd, zc_objset_stats) == 12704);
    assert!(offset_of!(ZfsCmd, zc_begin_record) == 12992);
    assert!(offset_of!(ZfsCmd, zc_inject_record) == 13296);
    assert!(offset_of!(ZfsCmd, zc_cleanup_fd) == 13664);
    assert!(offset_of!(ZfsCmd, zc_simple) == 13668);
    assert!(offset_of!(ZfsCmd, zc_pad) == 13669);
    assert!(offset_of!(ZfsCmd, zc_sendobj) == 13672);
    assert!(offset_of!(ZfsCmd, zc_fromobj) == 13680);
    assert!(offset_of!(ZfsCmd, zc_createtxg) == 13688);
    assert!(offset_of!(ZfsCmd, zc_stat) == 13696);
    assert!(offset_of!(ZfsCmd, zc_zoneid) == 13736);
    assert!(size_of::<DmuObjsetStats>() == 288);
    assert!(offset_of!(DmuObjsetStats, dds_type) == 24);
    assert!(offset_of!(DmuObjsetStats, dds_is_snapshot) == 28);
    assert!(offset_of!(DmuObjsetStats, dds_origin) == 31);
    assert!(offset_of!(DmuObjsetStats, dds_flags) == 287);
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{AbiDecl as Decl, abi_decl as find, abi_decls as decls, zfs_source};

    fn check(decl: &Decl, size: usize, ours: &[(&str, usize)]) {
        assert_eq!(decl.bits, size * 8, "size of {}", decl.open);
        let theirs: Vec<(&str, usize)> = decl.members.iter().map(|(n, o)| (n.as_str(), o.unwrap() / 8)).collect();
        assert_eq!(theirs, ours, "members of {}", decl.open);
    }

    #[test]
    fn structures_match_the_abi_of_the_zfs_tree() {
        let Some(abi) = zfs_source("lib/libzfs_core/libzfs_core.abi") else {
            return;
        };
        let decls = decls(&abi);
        macro_rules! offsets {
            ($t:ty: $($name:literal $field:ident),* $(,)?) => {
                [$(($name, offset_of!($t, $field))),*]
            };
        }
        check(
            find(&decls, "<class-decl name='zfs_cmd' "),
            size_of::<ZfsCmd>(),
            &offsets!(ZfsCmd: "zc_name" zc_name, "zc_nvlist_src" zc_nvlist_src,
                "zc_nvlist_src_size" zc_nvlist_src_size, "zc_nvlist_dst" zc_nvlist_dst,
                "zc_nvlist_dst_size" zc_nvlist_dst_size, "zc_nvlist_dst_filled" zc_nvlist_dst_filled,
                "zc_pad2" zc_pad2, "zc_history" zc_history, "zc_value" zc_value, "zc_string" zc_string,
                "zc_guid" zc_guid, "zc_nvlist_conf" zc_nvlist_conf, "zc_nvlist_conf_size" zc_nvlist_conf_size,
                "zc_cookie" zc_cookie, "zc_objset_type" zc_objset_type, "zc_perm_action" zc_perm_action,
                "zc_history_len" zc_history_len, "zc_history_offset" zc_history_offset, "zc_obj" zc_obj,
                "zc_iflags" zc_iflags, "zc_share" zc_share, "zc_objset_stats" zc_objset_stats,
                "zc_begin_record" zc_begin_record, "" zc_inject_record, "zc_cleanup_fd" zc_cleanup_fd,
                "zc_simple" zc_simple, "zc_pad" zc_pad, "zc_sendobj" zc_sendobj, "zc_fromobj" zc_fromobj,
                "zc_createtxg" zc_createtxg, "zc_stat" zc_stat, "zc_zoneid" zc_zoneid),
        );
        check(
            find(&decls, "<class-decl name='dmu_objset_stats' "),
            size_of::<DmuObjsetStats>(),
            &offsets!(DmuObjsetStats: "dds_num_clones" dds_num_clones, "dds_creation_txg" dds_creation_txg,
                "dds_guid" dds_guid, "dds_type" dds_type, "dds_is_snapshot" dds_is_snapshot,
                "dds_inconsistent" dds_inconsistent, "dds_redacted" dds_redacted, "dds_origin" dds_origin,
                "dds_flags" dds_flags),
        );
        let inject = decls
            .iter()
            .find(|d| d.members.iter().any(|(n, _)| n == "zc_inject_record"))
            .expect("the union that holds zc_inject_record");
        assert_eq!(inject.bits, size_of::<[u64; 46]>() * 8);
        let shared = decls
            .iter()
            .find(|d| d.members.iter().any(|(n, _)| n == "zc_defer_destroy"))
            .expect("the struct that shares the union with zc_inject_record");
        assert_eq!(shared.bits, inject.bits);
        let at = |name: &str| shared.members.iter().find(|(n, _)| n == name).unwrap().1;
        assert_eq!(at("zc_defer_destroy"), Some(DEFER_DESTROY * 8));
        assert_eq!(at("zc_flags"), Some(FLAGS * 8));
    }

    #[test]
    fn defer_destroy_and_flags_are_set_where_the_kernel_reads_them_and_nowhere_else() {
        let union_bytes = |cmd: &ZfsCmd| -> Vec<u8> {
            cmd.zc_inject_record
                .iter()
                .flat_map(|word| word.to_ne_bytes())
                .collect()
        };
        let mut cmd = ZfsCmd::new();
        cmd.set_defer_destroy(true);
        let bytes = union_bytes(&cmd);
        assert_eq!(u32::from_ne_bytes(bytes[DEFER_DESTROY..][..4].try_into().unwrap()), 1);
        assert_eq!(bytes.iter().filter(|&&b| b != 0).count(), 1);
        assert_eq!(cmd.defer_destroy(), 1);
        let mut cmd = ZfsCmd::new();
        cmd.set_flags(0x0102_0304);
        let bytes = union_bytes(&cmd);
        assert_eq!(u32::from_ne_bytes(bytes[FLAGS..][..4].try_into().unwrap()), 0x0102_0304);
        assert_eq!(bytes.iter().filter(|&&b| b != 0).count(), 4);
        assert_eq!((cmd.flags(), cmd.defer_destroy()), (0x0102_0304, 0));
    }
}
