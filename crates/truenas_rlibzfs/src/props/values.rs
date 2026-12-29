// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::IndexValue;

const fn v(name: &'static str, value: u64) -> IndexValue {
    IndexValue { name, value }
}

pub(super) static ON_OFF: &[IndexValue] = &[v("off", 0), v("on", 1)];
pub(super) static CHECKSUM: &[IndexValue] = &[
    v("on", 1),
    v("off", 2),
    v("fletcher2", 6),
    v("fletcher4", 7),
    v("sha256", 8),
    v("noparity", 10),
    v("sha512", 11),
    v("skein", 12),
    v("edonr", 13),
    v("blake3", 14),
];
pub(super) static COMPRESSION: &[IndexValue] = &[
    v("on", 1),
    v("off", 2),
    v("lzjb", 3),
    v("gzip", 10),
    v("gzip-1", 5),
    v("gzip-2", 6),
    v("gzip-3", 7),
    v("gzip-4", 8),
    v("gzip-5", 9),
    v("gzip-6", 10),
    v("gzip-7", 11),
    v("gzip-8", 12),
    v("gzip-9", 13),
    v("zle", 14),
    v("lz4", 15),
    v("zstd", 16),
    v("zstd-fast", 13200),
    v("zstd-1", 144),
    v("zstd-2", 272),
    v("zstd-3", 400),
    v("zstd-4", 528),
    v("zstd-5", 656),
    v("zstd-6", 784),
    v("zstd-7", 912),
    v("zstd-8", 1040),
    v("zstd-9", 1168),
    v("zstd-10", 1296),
    v("zstd-11", 1424),
    v("zstd-12", 1552),
    v("zstd-13", 1680),
    v("zstd-14", 1808),
    v("zstd-15", 1936),
    v("zstd-16", 2064),
    v("zstd-17", 2192),
    v("zstd-18", 2320),
    v("zstd-19", 2448),
    v("zstd-fast-1", 13200),
    v("zstd-fast-2", 13328),
    v("zstd-fast-3", 13456),
    v("zstd-fast-4", 13584),
    v("zstd-fast-5", 13712),
    v("zstd-fast-6", 13840),
    v("zstd-fast-7", 13968),
    v("zstd-fast-8", 14096),
    v("zstd-fast-9", 14224),
    v("zstd-fast-10", 14352),
    v("zstd-fast-20", 14480),
    v("zstd-fast-30", 14608),
    v("zstd-fast-40", 14736),
    v("zstd-fast-50", 14864),
    v("zstd-fast-60", 14992),
    v("zstd-fast-70", 15120),
    v("zstd-fast-80", 15248),
    v("zstd-fast-90", 15376),
    v("zstd-fast-100", 15504),
    v("zstd-fast-500", 15632),
    v("zstd-fast-1000", 15760),
];
pub(super) static SNAPDIR: &[IndexValue] = &[v("hidden", 0), v("visible", 1), v("disabled", 2)];
pub(super) static ACLMODE: &[IndexValue] = &[
    v("discard", 0),
    v("groupmask", 2),
    v("passthrough", 3),
    v("restricted", 4),
];
pub(super) static ACLINHERIT: &[IndexValue] = &[
    v("discard", 0),
    v("noallow", 1),
    v("restricted", 4),
    v("passthrough", 3),
    v("secure", 4),
    v("passthrough-x", 5),
];
pub(super) static CANMOUNT: &[IndexValue] = &[v("off", 0), v("on", 1), v("noauto", 2)];
pub(super) static XATTR: &[IndexValue] = &[v("off", 0), v("sa", 2), v("on", 2), v("dir", 1)];
pub(super) static COPIES: &[IndexValue] = &[v("1", 1), v("2", 2), v("3", 3)];
pub(super) static VERSION: &[IndexValue] = &[v("1", 1), v("2", 2), v("3", 3), v("4", 4), v("5", 5), v("current", 5)];
pub(super) static NORMALIZATION: &[IndexValue] = &[
    v("none", 0),
    v("formD", 16),
    v("formKC", 96),
    v("formC", 80),
    v("formKD", 32),
];
pub(super) static CASESENSITIVITY: &[IndexValue] = &[v("sensitive", 0), v("insensitive", 1), v("mixed", 2)];
pub(super) static PRIMARYCACHE: &[IndexValue] = &[v("none", 0), v("metadata", 1), v("all", 2)];
pub(super) static LOGBIAS: &[IndexValue] = &[v("latency", 0), v("throughput", 1)];
pub(super) static DEDUP: &[IndexValue] = &[
    v("on", 1),
    v("off", 2),
    v("verify", 257),
    v("sha256", 8),
    v("sha256,verify", 264),
    v("sha512", 11),
    v("sha512,verify", 267),
    v("skein", 12),
    v("skein,verify", 268),
    v("edonr,verify", 269),
    v("blake3", 14),
    v("blake3,verify", 270),
];
pub(super) static SYNC: &[IndexValue] = &[v("standard", 0), v("always", 1), v("disabled", 2)];
pub(super) static DNODESIZE: &[IndexValue] = &[
    v("legacy", 0),
    v("auto", 1),
    v("1k", 1024),
    v("2k", 2048),
    v("4k", 4096),
    v("8k", 8192),
    v("16k", 16384),
];
pub(super) static VOLMODE: &[IndexValue] = &[v("default", 0), v("full", 1), v("geom", 1), v("dev", 2), v("none", 3)];
pub(super) static SNAPDEV: &[IndexValue] = &[v("hidden", 0), v("visible", 1)];
pub(super) static ACLTYPE: &[IndexValue] = &[
    v("off", 0),
    v("posix", 1),
    v("nfsv4", 2),
    v("disabled", 0),
    v("noacl", 0),
    v("posixacl", 1),
];
pub(super) static REDUNDANT_METADATA: &[IndexValue] = &[v("all", 0), v("most", 1), v("some", 2), v("none", 3)];
pub(super) static ENCRYPTION: &[IndexValue] = &[
    v("on", 1),
    v("off", 2),
    v("aes-128-ccm", 3),
    v("aes-192-ccm", 4),
    v("aes-256-ccm", 5),
    v("aes-128-gcm", 6),
    v("aes-192-gcm", 7),
    v("aes-256-gcm", 8),
];
pub(super) static KEYFORMAT: &[IndexValue] = &[v("none", 0), v("raw", 1), v("hex", 2), v("passphrase", 3)];
pub(super) static KEYSTATUS: &[IndexValue] = &[v("none", 0), v("unavailable", 1), v("available", 2)];
pub(super) static DIRECT: &[IndexValue] = &[v("disabled", 0), v("standard", 1), v("always", 2)];
pub(super) static FAILMODE: &[IndexValue] = &[v("wait", 0), v("continue", 1), v("panic", 2)];
pub(super) static ALLOCATING: &[IndexValue] = &[v("off", 0), v("on", 1), v("-", 2)];
pub(super) static SCHEDULER: &[IndexValue] = &[v("auto", 0), v("on", 1), v("off", 2)];
pub(super) static ALLOC_BIAS: &[IndexValue] = &[v("none", 0), v("log", 1), v("special", 2), v("dedup", 3)];
