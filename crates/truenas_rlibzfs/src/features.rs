// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

bitflags::bitflags! {
    /// How a pool feature behaves (`zfeature_flags_t`, `include/zfeature_common.h`).
    #[derive(Copy, Clone, Debug, Eq, Hash, PartialEq)]
    pub struct FeatureFlags: u32 {
        /// A module without the feature can import a pool in which it is active, read-only.
        const READONLY_COMPAT = 1 << 0;
        /// The feature is needed to read the pool's meta object set.
        const MOS = 1 << 1;
        /// Enabling the feature activates it.
        const ACTIVATE_ON_ENABLE = 1 << 2;
        /// The resources that use the feature are what activate it.
        const PER_DATASET = 1 << 3;
        /// `zpool upgrade` does not enable the feature.
        const NO_UPGRADE = 1 << 4;
    }
}

/// A pool feature as the ZFS tree registers it (`zfeature_info_t`, `module/zcommon/zfeature_common.c`).
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct FeatureDesc {
    /// The GUID that pools record, such as `com.delphix:async_destroy`.
    pub guid: &'static str,
    /// The name that pool properties use after `feature@`.
    pub name: &'static str,
    /// How the feature behaves.
    pub flags: FeatureFlags,
    /// The names of the features it needs.
    pub depends: &'static [&'static str],
}

impl FeatureDesc {
    const fn new(
        guid: &'static str,
        name: &'static str,
        flags: FeatureFlags,
        depends: &'static [&'static str],
    ) -> Self {
        Self {
            guid,
            name,
            flags,
            depends,
        }
    }
}

#[cfg(test)]
pub(crate) fn every_feature_but(left: &[&str]) -> Vec<&'static str> {
    features()
        .iter()
        .map(|feature| feature.name)
        .filter(|name| !left.contains(name))
        .collect()
}

pub(crate) fn supported(guids: &[String], guid: &str) -> bool {
    guids.binary_search_by(|known| known.as_str().cmp(guid)).is_ok()
}

/// Every pool feature of the ZFS tree, in the order of `spa_feature_t` (`include/zfeature_common.h`).
pub fn features() -> &'static [FeatureDesc] {
    &FEATURES
}

use FeatureFlags as F;

pub(crate) static FEATURES: [FeatureDesc; 47] = [
    FeatureDesc::new("com.delphix:async_destroy", "async_destroy", F::READONLY_COMPAT, &[]),
    FeatureDesc::new("com.delphix:empty_bpobj", "empty_bpobj", F::READONLY_COMPAT, &[]),
    FeatureDesc::new("org.illumos:lz4_compress", "lz4_compress", F::ACTIVATE_ON_ENABLE, &[]),
    FeatureDesc::new(
        "com.joyent:multi_vdev_crash_dump",
        "multi_vdev_crash_dump",
        F::empty(),
        &[],
    ),
    FeatureDesc::new(
        "com.delphix:spacemap_histogram",
        "spacemap_histogram",
        F::READONLY_COMPAT,
        &[],
    ),
    FeatureDesc::new("com.delphix:enabled_txg", "enabled_txg", F::READONLY_COMPAT, &[]),
    FeatureDesc::new(
        "com.delphix:hole_birth",
        "hole_birth",
        F::MOS.union(F::ACTIVATE_ON_ENABLE),
        &["enabled_txg"],
    ),
    FeatureDesc::new("com.delphix:extensible_dataset", "extensible_dataset", F::empty(), &[]),
    FeatureDesc::new(
        "com.delphix:embedded_data",
        "embedded_data",
        F::MOS.union(F::ACTIVATE_ON_ENABLE),
        &[],
    ),
    FeatureDesc::new(
        "com.delphix:bookmarks",
        "bookmarks",
        F::READONLY_COMPAT,
        &["extensible_dataset"],
    ),
    FeatureDesc::new(
        "com.joyent:filesystem_limits",
        "filesystem_limits",
        F::READONLY_COMPAT,
        &["extensible_dataset"],
    ),
    FeatureDesc::new(
        "org.open-zfs:large_blocks",
        "large_blocks",
        F::PER_DATASET,
        &["extensible_dataset"],
    ),
    FeatureDesc::new(
        "org.zfsonlinux:large_dnode",
        "large_dnode",
        F::PER_DATASET,
        &["extensible_dataset"],
    ),
    FeatureDesc::new("org.illumos:sha512", "sha512", F::PER_DATASET, &["extensible_dataset"]),
    FeatureDesc::new("org.illumos:skein", "skein", F::PER_DATASET, &["extensible_dataset"]),
    FeatureDesc::new("org.illumos:edonr", "edonr", F::PER_DATASET, &["extensible_dataset"]),
    FeatureDesc::new(
        "org.zfsonlinux:userobj_accounting",
        "userobj_accounting",
        F::READONLY_COMPAT.union(F::PER_DATASET),
        &["extensible_dataset"],
    ),
    FeatureDesc::new(
        "com.datto:encryption",
        "encryption",
        F::PER_DATASET,
        &["extensible_dataset", "bookmark_v2"],
    ),
    FeatureDesc::new(
        "org.zfsonlinux:project_quota",
        "project_quota",
        F::READONLY_COMPAT.union(F::PER_DATASET),
        &["extensible_dataset"],
    ),
    FeatureDesc::new("com.delphix:device_removal", "device_removal", F::MOS, &[]),
    FeatureDesc::new(
        "com.delphix:obsolete_counts",
        "obsolete_counts",
        F::READONLY_COMPAT,
        &["extensible_dataset", "device_removal"],
    ),
    FeatureDesc::new(
        "com.delphix:zpool_checkpoint",
        "zpool_checkpoint",
        F::READONLY_COMPAT,
        &[],
    ),
    FeatureDesc::new(
        "com.delphix:spacemap_v2",
        "spacemap_v2",
        F::READONLY_COMPAT.union(F::ACTIVATE_ON_ENABLE),
        &[],
    ),
    FeatureDesc::new(
        "org.zfsonlinux:allocation_classes",
        "allocation_classes",
        F::READONLY_COMPAT,
        &[],
    ),
    FeatureDesc::new("com.datto:resilver_defer", "resilver_defer", F::READONLY_COMPAT, &[]),
    FeatureDesc::new(
        "com.datto:bookmark_v2",
        "bookmark_v2",
        F::empty(),
        &["extensible_dataset", "bookmarks"],
    ),
    FeatureDesc::new(
        "com.delphix:redaction_bookmarks",
        "redaction_bookmarks",
        F::empty(),
        &["bookmark_v2", "extensible_dataset", "bookmarks"],
    ),
    FeatureDesc::new(
        "com.delphix:redacted_datasets",
        "redacted_datasets",
        F::PER_DATASET,
        &["extensible_dataset"],
    ),
    FeatureDesc::new(
        "com.delphix:bookmark_written",
        "bookmark_written",
        F::empty(),
        &["bookmark_v2", "extensible_dataset", "bookmarks"],
    ),
    FeatureDesc::new(
        "com.delphix:log_spacemap",
        "log_spacemap",
        F::READONLY_COMPAT,
        &["spacemap_v2"],
    ),
    FeatureDesc::new(
        "com.delphix:livelist",
        "livelist",
        F::READONLY_COMPAT,
        &["extensible_dataset"],
    ),
    FeatureDesc::new("org.openzfs:device_rebuild", "device_rebuild", F::READONLY_COMPAT, &[]),
    FeatureDesc::new(
        "org.freebsd:zstd_compress",
        "zstd_compress",
        F::PER_DATASET,
        &["extensible_dataset"],
    ),
    FeatureDesc::new("org.openzfs:draid", "draid", F::MOS, &[]),
    FeatureDesc::new(
        "org.openzfs:zilsaxattr",
        "zilsaxattr",
        F::READONLY_COMPAT.union(F::PER_DATASET),
        &["extensible_dataset"],
    ),
    FeatureDesc::new("com.delphix:head_errlog", "head_errlog", F::ACTIVATE_ON_ENABLE, &[]),
    FeatureDesc::new("org.openzfs:blake3", "blake3", F::PER_DATASET, &["extensible_dataset"]),
    FeatureDesc::new(
        "com.fudosecurity:block_cloning",
        "block_cloning",
        F::READONLY_COMPAT,
        &[],
    ),
    FeatureDesc::new("com.klarasystems:vdev_zaps_v2", "vdev_zaps_v2", F::MOS, &[]),
    FeatureDesc::new(
        "com.delphix:redaction_list_spill",
        "redaction_list_spill",
        F::empty(),
        &["redaction_bookmarks"],
    ),
    FeatureDesc::new("org.openzfs:raidz_expansion", "raidz_expansion", F::MOS, &[]),
    FeatureDesc::new("com.klarasystems:fast_dedup", "fast_dedup", F::READONLY_COMPAT, &[]),
    FeatureDesc::new(
        "org.zfsonlinux:longname",
        "longname",
        F::PER_DATASET,
        &["extensible_dataset"],
    ),
    FeatureDesc::new(
        "com.klarasystems:large_microzap",
        "large_microzap",
        F::READONLY_COMPAT.union(F::PER_DATASET),
        &["extensible_dataset", "large_blocks"],
    ),
    FeatureDesc::new(
        "com.klarasystems:dynamic_gang_header",
        "dynamic_gang_header",
        F::MOS.union(F::NO_UPGRADE),
        &[],
    ),
    FeatureDesc::new(
        "com.truenas:block_cloning_endian",
        "block_cloning_endian",
        F::READONLY_COMPAT,
        &[],
    ),
    FeatureDesc::new(
        "com.truenas:physical_rewrite",
        "physical_rewrite",
        F::READONLY_COMPAT.union(F::PER_DATASET),
        &["extensible_dataset"],
    ),
];

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use truenas_zfs_ioctl::testing::{MODULE_DIR, sysfs_only};

    use super::*;

    #[test]
    fn the_feature_table_matches_the_zfs_tree() {
        let Some(path) = std::env::var_os("TRUENAS_RLIBZFS_PROPORACLE") else {
            assert!(
                std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_PROPORACLE").is_none(),
                "TRUENAS_RLIBZFS_REQUIRE_PROPORACLE is set but TRUENAS_RLIBZFS_PROPORACLE is not"
            );
            eprintln!("skipped: TRUENAS_RLIBZFS_PROPORACLE does not name a proporacle binary");
            return;
        };
        let out = Command::new(&path).output().unwrap();
        assert!(out.status.success());
        let tree: Vec<String> = String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .filter(|line| line.starts_with("feature\t"))
            .map(str::to_owned)
            .collect();
        let ours: Vec<String> = features()
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let mut line = format!("feature\t{i}\t{}\t{}\t{}\t", f.guid, f.name, f.flags.bits());
                line.push_str(&f.depends.join(","));
                line
            })
            .collect();
        assert_eq!(ours, tree);
    }

    #[test]
    fn the_feature_table_matches_the_loaded_module() {
        if !Path::new(MODULE_DIR).exists() {
            assert!(
                std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_ZFS").is_none(),
                "TRUENAS_RLIBZFS_REQUIRE_ZFS is set but {MODULE_DIR} does not exist"
            );
            eprintln!("skipped: {MODULE_DIR} does not exist");
            return;
        }
        let mut loaded: Vec<(String, String, u32)> = sysfs_only()
            .unwrap()
            .supported_pool_features()
            .unwrap()
            .into_iter()
            .map(|f| {
                let mut flags = FeatureFlags::empty();
                flags.set(FeatureFlags::READONLY_COMPAT, f.readonly_compatible);
                flags.set(FeatureFlags::MOS, f.required_for_mos);
                flags.set(FeatureFlags::ACTIVATE_ON_ENABLE, f.activate_on_enable);
                flags.set(FeatureFlags::PER_DATASET, f.per_dataset);
                (f.guid, f.name, flags.bits())
            })
            .collect();
        loaded.sort();
        let mut ours: Vec<(String, String, u32)> = features()
            .iter()
            .map(|f| {
                (
                    f.guid.to_owned(),
                    f.name.to_owned(),
                    (f.flags - FeatureFlags::NO_UPGRADE).bits(),
                )
            })
            .collect();
        ours.sort();
        assert_eq!(loaded, ours);
    }
}
