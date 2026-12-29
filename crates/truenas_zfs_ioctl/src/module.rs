// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use crate::device::ZfsDevice;
use crate::error::Error;

/// How a property's value is typed (`zprop_type_t`, `include/zfs_prop.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropertyType {
    /// A number.
    Number,
    /// A string.
    String,
    /// One of a fixed set of names, each stored as a number.
    Index,
}

/// A pool feature that the loaded module supports, from `features.pool` in its sysfs directory
/// (`pool_feature_show`, `module/os/linux/zfs/zfs_sysfs.c`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PoolFeature {
    /// The feature's GUID, such as `com.delphix:async_destroy`.
    pub guid: String,
    /// The name that pool properties use after `feature@`, such as `async_destroy`.
    pub name: String,
    /// What the feature does.
    pub description: String,
    /// Whether a module without the feature can import a pool in which it is active, read-only.
    pub readonly_compatible: bool,
    /// Whether the feature is needed to read the pool's meta object set.
    pub required_for_mos: bool,
    /// Whether enabling the feature activates it.
    pub activate_on_enable: bool,
    /// Whether the datasets that use the feature are what activate it.
    pub per_dataset: bool,
}

/// The objects a property belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropertyClass {
    /// Dataset properties.
    Dataset,
    /// Pool properties.
    Pool,
    /// Vdev properties.
    Vdev,
}

/// What the loaded module says about a property (`zprop_sysfs_show`, `module/os/linux/zfs/zfs_sysfs.c`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PropertyInfo {
    /// The property's name.
    pub name: String,
    /// How its value is typed.
    pub prop_type: PropertyType,
    /// The default value as text, empty when there is none.
    pub default: String,
    /// The values the property takes, as the command-line tools describe them, such as `on | off`.
    pub values: String,
    /// Whether the property cannot be set.
    pub readonly: bool,
    /// Whether the property can be set only at creation.
    pub setonce: bool,
    /// Whether listings of every property show it.
    pub visible: bool,
    /// The dataset types a dataset property applies to, such as `filesystem` and `volume`. Empty for pool and vdev
    /// properties.
    pub datasets: Vec<String>,
}

impl ZfsDevice {
    /// Every pool feature the loaded module supports, sorted by GUID.
    ///
    /// # Errors
    ///
    /// [`Error::Sysfs`] when a file of the module's sysfs directory cannot be read or holds something unexpected.
    pub fn supported_pool_features(&self) -> Result<Vec<PoolFeature>, Error> {
        let module = &self.module;
        let line = |guid: &str, attr: &str| module.read_line(&format!("features.pool/{guid}/{attr}"));
        let flag = |guid: &str, attr: &str| module.read_flag(&format!("features.pool/{guid}/{attr}"));
        module
            .names("features.pool")?
            .into_iter()
            .map(|guid| {
                Ok(PoolFeature {
                    name: line(&guid, "uname")?,
                    description: line(&guid, "description")?,
                    readonly_compatible: flag(&guid, "readonly_compatible")?,
                    required_for_mos: flag(&guid, "required_for_mos")?,
                    activate_on_enable: flag(&guid, "activate_on_enable")?,
                    per_dataset: flag(&guid, "per_dataset")?,
                    guid,
                })
            })
            .collect()
    }

    /// The GUID of every pool feature the loaded module supports, sorted, which takes one directory listing where
    /// [`ZfsDevice::supported_pool_features`] reads each feature's files.
    ///
    /// # Errors
    ///
    /// [`Error::Sysfs`] when the module's feature directory cannot be listed.
    pub fn supported_pool_feature_guids(&self) -> Result<Vec<String>, Error> {
        self.module.names("features.pool")
    }

    /// What the loaded module says about each property of a class, sorted by name.
    ///
    /// # Errors
    ///
    /// [`Error::Sysfs`] when a file of the module's sysfs directory cannot be read or holds something unexpected.
    pub fn supported_properties(&self, class: PropertyClass) -> Result<Vec<PropertyInfo>, Error> {
        let module = &self.module;
        let dir = match class {
            PropertyClass::Dataset => "properties.dataset",
            PropertyClass::Pool => "properties.pool",
            PropertyClass::Vdev => "properties.vdev",
        };
        module
            .names(dir)?
            .into_iter()
            .map(|name| {
                let attr = |attr: &str| format!("{dir}/{name}/{attr}");
                let type_attr = attr("type");
                let prop_type = match module.read_line(&type_attr)?.as_str() {
                    "number" => PropertyType::Number,
                    "string" => PropertyType::String,
                    "index" => PropertyType::Index,
                    _ => return Err(module.invalid(&type_attr, "a property type that is not number, string or index")),
                };
                let datasets = match class {
                    PropertyClass::Dataset => module
                        .read_line(&attr("datasets"))?
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect(),
                    PropertyClass::Pool | PropertyClass::Vdev => Vec::new(),
                };
                Ok(PropertyInfo {
                    prop_type,
                    default: module.read_line(&attr("default"))?,
                    values: module.read_line(&attr("values"))?,
                    readonly: module.read_flag(&attr("readonly"))?,
                    setonce: module.read_flag(&attr("setonce"))?,
                    visible: module.read_flag(&attr("visible"))?,
                    datasets,
                    name,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::kernel::sysfs::MODULE_DIR;

    #[test]
    fn the_module_sysfs_directory_reads_as_features_and_properties() {
        if !Path::new(MODULE_DIR).exists() {
            assert!(
                std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_ZFS").is_none(),
                "TRUENAS_RLIBZFS_REQUIRE_ZFS is set but {MODULE_DIR} does not exist"
            );
            eprintln!("skipped: {MODULE_DIR} does not exist");
            return;
        }
        let dev = crate::testing::sysfs_only().unwrap();
        let features = dev.supported_pool_features().unwrap();
        let destroy = features.iter().find(|f| f.guid == "com.delphix:async_destroy").unwrap();
        assert_eq!(destroy.name, "async_destroy");
        assert!(destroy.readonly_compatible && !destroy.required_for_mos);
        let bookmarks = features.iter().find(|f| f.guid == "com.datto:bookmark_v2").unwrap();
        assert!(!bookmarks.readonly_compatible);
        let find = |props: &[PropertyInfo], name: &str| props.iter().find(|p| p.name == name).unwrap().clone();
        let dataset = dev.supported_properties(PropertyClass::Dataset).unwrap();
        let compression = find(&dataset, "compression");
        assert_eq!(
            (compression.prop_type, compression.default.as_str()),
            (PropertyType::Index, "on")
        );
        assert!(!compression.readonly && compression.visible);
        assert_eq!(compression.datasets, ["filesystem", "volume"]);
        let normalization = find(&dataset, "normalization");
        assert!(normalization.setonce);
        let pool = dev.supported_properties(PropertyClass::Pool).unwrap();
        let size = find(&pool, "size");
        assert_eq!(size.prop_type, PropertyType::Number);
        assert!(size.readonly && size.datasets.is_empty());
        let vdev = dev.supported_properties(PropertyClass::Vdev).unwrap();
        assert_eq!(find(&vdev, "path").prop_type, PropertyType::String);
    }
}
