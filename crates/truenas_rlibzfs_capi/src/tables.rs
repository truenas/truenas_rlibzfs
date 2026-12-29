// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! What the library knows of properties, features and names without asking the module.

use std::ffi::{c_char, c_int};
use std::mem::MaybeUninit;
use std::sync::LazyLock;

use truenas_rlibzfs::{
    EncryptionInfo, Error, FeatureDesc, FeatureFlags, IndexValue, PoolProp, PoolPropSet, PoolRefusal, PropAttr,
    PropDesc, Property, PropertyClass, PropertyRefusal, PropertyType, ResourceRefusal, VdevProp, ZfsProp, ZfsPropSet,
    ZfsType, ZfsTypes, check_pool_name, check_resource_name, features,
};

use crate::block::{Arena, Owned};
use crate::call::{pointer, status};
use crate::give::{Give, Names, array, give, name, names_of};
use crate::take::{arg, choice, listed};

/// The type of a resource or bookmark. A property's description also has the types of pools and vdevs.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_type {
    /// A filesystem.
    RLIBZFS_TYPE_FILESYSTEM = 1,
    /// A snapshot of a filesystem or volume.
    RLIBZFS_TYPE_SNAPSHOT = 2,
    /// A volume.
    RLIBZFS_TYPE_VOLUME = 4,
    /// A pool.
    RLIBZFS_TYPE_POOL = 8,
    /// A bookmark of a filesystem or volume.
    RLIBZFS_TYPE_BOOKMARK = 16,
    /// A vdev.
    RLIBZFS_TYPE_VDEV = 32,
}

choice!(ZfsType => rlibzfs_type {
    Filesystem: RLIBZFS_TYPE_FILESYSTEM,
    Volume: RLIBZFS_TYPE_VOLUME,
    Snapshot: RLIBZFS_TYPE_SNAPSHOT,
    Bookmark: RLIBZFS_TYPE_BOOKMARK,
});

const _: () = {
    use rlibzfs_type::*;
    assert!(ZfsTypes::FILESYSTEM.bits() == RLIBZFS_TYPE_FILESYSTEM as u32);
    assert!(ZfsTypes::SNAPSHOT.bits() == RLIBZFS_TYPE_SNAPSHOT as u32);
    assert!(ZfsTypes::VOLUME.bits() == RLIBZFS_TYPE_VOLUME as u32);
    assert!(ZfsTypes::POOL.bits() == RLIBZFS_TYPE_POOL as u32);
    assert!(ZfsTypes::BOOKMARK.bits() == RLIBZFS_TYPE_BOOKMARK as u32);
    assert!(ZfsTypes::VDEV.bits() == RLIBZFS_TYPE_VDEV as u32);
};

/// The objects that properties belong to.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_property_class {
    /// Filesystems, volumes and snapshots.
    RLIBZFS_PROPERTY_CLASS_RESOURCE = 1,
    /// Pools.
    RLIBZFS_PROPERTY_CLASS_POOL = 2,
    /// Vdevs.
    RLIBZFS_PROPERTY_CLASS_VDEV = 3,
}

choice!(PropertyClass => rlibzfs_property_class {
    Dataset: RLIBZFS_PROPERTY_CLASS_RESOURCE,
    Pool: RLIBZFS_PROPERTY_CLASS_POOL,
    Vdev: RLIBZFS_PROPERTY_CLASS_VDEV,
});

/// How the value of a property is typed.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_property_type {
    /// A number.
    RLIBZFS_PROPERTY_TYPE_NUMBER = 1,
    /// Text.
    RLIBZFS_PROPERTY_TYPE_STRING = 2,
    /// One of a fixed set of names, each of which stands for a number.
    RLIBZFS_PROPERTY_TYPE_INDEX = 3,
}

choice!(PropertyType => rlibzfs_property_type {
    Number: RLIBZFS_PROPERTY_TYPE_NUMBER,
    String: RLIBZFS_PROPERTY_TYPE_STRING,
    Index: RLIBZFS_PROPERTY_TYPE_INDEX,
});

/// When a property can be set.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_property_attr {
    /// At any time, and children do not inherit it.
    RLIBZFS_PROPERTY_ATTR_DEFAULT = 1,
    /// Never.
    RLIBZFS_PROPERTY_ATTR_READONLY = 2,
    /// At any time, and children inherit it.
    RLIBZFS_PROPERTY_ATTR_INHERIT = 3,
    /// At creation only. It is inherited when it is not set.
    RLIBZFS_PROPERTY_ATTR_ONETIME = 4,
    /// At creation only. It takes its default when it is not set.
    RLIBZFS_PROPERTY_ATTR_ONETIME_DEFAULT = 5,
}

choice!(PropAttr => rlibzfs_property_attr {
    Default: RLIBZFS_PROPERTY_ATTR_DEFAULT,
    Readonly: RLIBZFS_PROPERTY_ATTR_READONLY,
    Inherit: RLIBZFS_PROPERTY_ATTR_INHERIT,
    Onetime: RLIBZFS_PROPERTY_ATTR_ONETIME,
    OnetimeDefault: RLIBZFS_PROPERTY_ATTR_ONETIME_DEFAULT,
});

/// A value of an index property.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_index_value {
    /// The name.
    pub name: *const c_char,
    /// The number that the kernel stores for it.
    pub value: u64,
}

give!(IndexValue => rlibzfs_index_value { name, value });

/// What ZFS has registered of a property.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_prop_desc {
    /// The name.
    pub name: *const c_char,
    /// How the value is typed.
    pub prop_type: rlibzfs_property_type,
    /// The default of a number, or the number of an index property's default value.
    pub default_number: u64,
    /// The default of a string property, or NULL when it has none.
    pub default_string: *const c_char,
    /// When the property can be set.
    pub attr: rlibzfs_property_attr,
    /// The types that have the property, as `RLIBZFS_TYPE_*` added up.
    pub types: u32,
    /// The values of an index property. A number can have more than one name, and `zfs` prints the first.
    pub values: *const rlibzfs_index_value,
    /// How many there are.
    pub num_values: usize,
}

impl Give for ZfsTypes {
    type C = u32;

    fn give(&self, _: &mut Arena) -> u32 {
        self.bits()
    }
}

impl Give for PropDesc {
    type C = rlibzfs_prop_desc;

    fn give(&self, arena: &mut Arena) -> rlibzfs_prop_desc {
        let (values, num_values) = array(self.values, arena);
        rlibzfs_prop_desc {
            name: self.name.give(arena),
            prop_type: self.prop_type.give(arena),
            default_number: self.default_number,
            default_string: self.default_string.give(arena),
            attr: self.attr.give(arena),
            types: self.types.give(arena),
            values,
            num_values,
        }
    }
}

/// A table that is made once and stays for as long as the program runs.
struct Fixed<T>(Owned<Table<T>>);

struct Table<T> {
    items: *const T,
    count: usize,
}

// SAFETY: nothing changes a table after it is made, and it is not freed.
unsafe impl<T> Send for Fixed<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for Fixed<T> {}

impl<T> Fixed<T> {
    fn new<R: Give<C = T>>(items: impl IntoIterator<Item = R>) -> Self {
        Self(Owned::new(|arena| {
            let (items, count) = array(items, arena);
            Table { items, count }
        }))
    }

    fn table(&self) -> &Table<T> {
        // SAFETY: the table is alive, and nothing changes it.
        unsafe { &*self.0.as_ptr() }
    }

    /// Gives C the items, and their number when it asks for it.
    ///
    /// # Safety
    ///
    /// `count` is NULL or points to a number that can be written.
    unsafe fn give(&self, count: *mut usize) -> *mut T {
        let table = self.table();
        // SAFETY: as the caller says.
        if let Some(count) = unsafe { count.as_mut() } {
            *count = table.count;
        }
        table.items.cast_mut()
    }
}

fn descs<P: Property>() -> Fixed<rlibzfs_prop_desc> {
    Fixed::new(P::all().iter().map(|prop| prop.desc()))
}

static RESOURCE_PROPS: LazyLock<Fixed<rlibzfs_prop_desc>> = LazyLock::new(descs::<ZfsProp>);
static POOL_PROPS: LazyLock<Fixed<rlibzfs_prop_desc>> = LazyLock::new(descs::<PoolProp>);
static VDEV_PROPS: LazyLock<Fixed<rlibzfs_prop_desc>> = LazyLock::new(descs::<VdevProp>);

fn of_class(class: PropertyClass) -> &'static Fixed<rlibzfs_prop_desc> {
    match class {
        PropertyClass::Dataset => &RESOURCE_PROPS,
        PropertyClass::Pool => &POOL_PROPS,
        PropertyClass::Vdev => &VDEV_PROPS,
    }
}

/// Every property of a class, in ZFS's order. The array is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_property_descs(
    of: MaybeUninit<rlibzfs_property_class>,
    count: *mut usize,
) -> *const rlibzfs_prop_desc {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { Ok(Some(of_class(arg!(of)).give(count))) })
}

/// The property of a class that has the name. It is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_property_desc(
    of: MaybeUninit<rlibzfs_property_class>,
    name: *const c_char,
) -> *const rlibzfs_prop_desc {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe {
        let class: PropertyClass = arg!(of);
        let name: &str = arg!(name);
        let index = match class {
            PropertyClass::Dataset => ZfsProp::from_name(name).map(Property::index),
            PropertyClass::Pool => PoolProp::from_name(name).map(Property::index),
            PropertyClass::Vdev => VdevProp::from_name(name).map(Property::index),
        };
        let index = index.ok_or_else(|| Error::PropertyRefused {
            property: name.to_owned(),
            reason: PropertyRefusal::Unknown,
        })?;
        Ok(Some(of_class(class).table().items.add(index).cast_mut()))
    })
}

/// The properties of a named set, which a read can take as they are. They cost what their properties cost, so ask for
/// the narrowest one that holds what the program reads.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_property_set {
    /// The properties of a filesystem.
    RLIBZFS_SET_FILESYSTEM = 1,
    /// The read-only properties of a filesystem.
    RLIBZFS_SET_FILESYSTEM_READONLY = 2,
    /// The properties that a snapshot of a filesystem has too.
    RLIBZFS_SET_FILESYSTEM_SNAPSHOT = 3,
    /// The read-only properties that a snapshot of a filesystem has too.
    RLIBZFS_SET_FILESYSTEM_SNAPSHOT_READONLY = 4,
    /// The properties of a volume.
    RLIBZFS_SET_VOLUME = 5,
    /// The read-only properties of a volume.
    RLIBZFS_SET_VOLUME_READONLY = 6,
    /// The properties that a snapshot of a volume has too.
    RLIBZFS_SET_VOLUME_SNAPSHOT = 7,
    /// The read-only properties that a snapshot of a volume has too.
    RLIBZFS_SET_VOLUME_SNAPSHOT_READONLY = 8,
    /// The space that a resource uses and has.
    RLIBZFS_SET_SPACE = 9,
    /// The properties that `encryption` of a resource is made of.
    RLIBZFS_SET_ENCRYPTION = 10,
    /// The properties of a pool that can be set.
    RLIBZFS_SET_POOL = 20,
    /// The read-only properties of a pool.
    RLIBZFS_SET_POOL_READONLY = 21,
    /// The space of each allocation class of a pool.
    RLIBZFS_SET_POOL_CLASS_SPACE = 22,
    /// The space of a pool, with that of each allocation class.
    RLIBZFS_SET_POOL_SPACE = 23,
}

fn resource_set(set: ZfsPropSet) -> Vec<&'static str> {
    set.iter().map(ZfsProp::name).collect()
}

fn pool_set(set: PoolPropSet) -> Vec<&'static str> {
    set.iter().map(PoolProp::name).collect()
}

static SETS: LazyLock<Vec<(rlibzfs_property_set, Fixed<*const c_char>)>> = LazyLock::new(|| {
    use rlibzfs_property_set::*;
    let sets = [
        (RLIBZFS_SET_FILESYSTEM, resource_set(ZfsPropSet::FILESYSTEM)),
        (
            RLIBZFS_SET_FILESYSTEM_READONLY,
            resource_set(ZfsPropSet::FILESYSTEM_READONLY),
        ),
        (
            RLIBZFS_SET_FILESYSTEM_SNAPSHOT,
            resource_set(ZfsPropSet::FILESYSTEM_SNAPSHOT),
        ),
        (
            RLIBZFS_SET_FILESYSTEM_SNAPSHOT_READONLY,
            resource_set(ZfsPropSet::FILESYSTEM_SNAPSHOT_READONLY),
        ),
        (RLIBZFS_SET_VOLUME, resource_set(ZfsPropSet::VOLUME)),
        (RLIBZFS_SET_VOLUME_READONLY, resource_set(ZfsPropSet::VOLUME_READONLY)),
        (RLIBZFS_SET_VOLUME_SNAPSHOT, resource_set(ZfsPropSet::VOLUME_SNAPSHOT)),
        (
            RLIBZFS_SET_VOLUME_SNAPSHOT_READONLY,
            resource_set(ZfsPropSet::VOLUME_SNAPSHOT_READONLY),
        ),
        (RLIBZFS_SET_SPACE, resource_set(ZfsPropSet::SPACE)),
        (RLIBZFS_SET_ENCRYPTION, resource_set(EncryptionInfo::PROPS)),
        (RLIBZFS_SET_POOL, pool_set(PoolPropSet::PROPERTIES)),
        (RLIBZFS_SET_POOL_READONLY, pool_set(PoolPropSet::READONLY)),
        (RLIBZFS_SET_POOL_CLASS_SPACE, pool_set(PoolPropSet::CLASS_SPACE)),
        (RLIBZFS_SET_POOL_SPACE, pool_set(PoolPropSet::SPACE)),
    ];
    sets.into_iter().map(|(set, names)| (set, Fixed::new(names))).collect()
});

/// The names of the properties in a set, which go into `props` of a read's arguments and their number into
/// `num_props`. The array is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_property_set_names(
    set: MaybeUninit<rlibzfs_property_set>,
    count: *mut usize,
) -> *const *const c_char {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe {
        let sets: Vec<_> = SETS.iter().map(|(set, names)| (*set, names)).collect();
        let names = listed(set, &sets).map_err(|fail| fail.at("set"))?;
        Ok(Some(names.give(count)))
    })
}

/// A module without the feature can import a pool in which it is active, read-only.
pub const RLIBZFS_FEATURE_READONLY_COMPAT: u32 = 1;
/// The feature is needed to read the pool's meta object set.
pub const RLIBZFS_FEATURE_MOS: u32 = 2;
/// Enabling the feature activates it.
pub const RLIBZFS_FEATURE_ACTIVATE_ON_ENABLE: u32 = 4;
/// The resources that use the feature are what activate it.
pub const RLIBZFS_FEATURE_PER_DATASET: u32 = 8;
/// An upgrade of a pool does not enable the feature.
pub const RLIBZFS_FEATURE_NO_UPGRADE: u32 = 16;

const _: () = {
    assert!(FeatureFlags::READONLY_COMPAT.bits() == RLIBZFS_FEATURE_READONLY_COMPAT);
    assert!(FeatureFlags::MOS.bits() == RLIBZFS_FEATURE_MOS);
    assert!(FeatureFlags::ACTIVATE_ON_ENABLE.bits() == RLIBZFS_FEATURE_ACTIVATE_ON_ENABLE);
    assert!(FeatureFlags::PER_DATASET.bits() == RLIBZFS_FEATURE_PER_DATASET);
    assert!(FeatureFlags::NO_UPGRADE.bits() == RLIBZFS_FEATURE_NO_UPGRADE);
    assert!(FeatureFlags::all().bits() == 31);
};

/// What ZFS has registered of a pool feature.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_feature_desc {
    /// The GUID that pools record, such as `com.delphix:async_destroy`.
    pub guid: *const c_char,
    /// The name, which pool properties have after `feature@`.
    pub name: *const c_char,
    /// How the feature behaves, as `RLIBZFS_FEATURE_*` added up.
    pub flags: u32,
    /// The names of the features that it needs.
    pub depends: *const *const c_char,
    /// How many there are.
    pub num_depends: usize,
}

impl Give for FeatureFlags {
    type C = u32;

    fn give(&self, _: &mut Arena) -> u32 {
        self.bits()
    }
}

give!(FeatureDesc => rlibzfs_feature_desc { guid, name, flags; depends: num_depends });

static FEATURES: LazyLock<Fixed<rlibzfs_feature_desc>> = LazyLock::new(|| Fixed::new(features()));

/// Every pool feature that the library knows, in ZFS's order. `rlibzfs_supported_pool_features()` tells which ones the
/// loaded module has. The array is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_features(count: *mut usize) -> *const rlibzfs_feature_desc {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe { Ok(Some(FEATURES.give(count))) })
}

static TYPE_NAMES: Names = Names::new(|| names_of(|kind: ZfsType| Some(kind.to_string())));

/// The name of a type, such as `filesystem`, or NULL for one that no resource or bookmark has. It is not freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_type_name(kind: MaybeUninit<rlibzfs_type>) -> *const c_char {
    // SAFETY: the caller keeps the header's rules.
    unsafe { name(&TYPE_NAMES, kind) }
}

/// Checks that a new pool could have the name. The error's text says which rule the name breaks.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_check_pool_name(name: *const c_char) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let name: &str = arg!(name);
        check_pool_name(name).map_err(|reason| Error::PoolRefused {
            pool: name.to_owned(),
            reason: PoolRefusal::BadName(reason),
        })?;
        Ok(())
    })
}

/// Checks that a resource or bookmark of the type could have the name. The error's text says which rule the name
/// breaks.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_check_resource_name(name: *const c_char, kind: MaybeUninit<rlibzfs_type>) -> c_int {
    // SAFETY: the caller keeps the header's rules.
    status(|| unsafe {
        let name: &str = arg!(name);
        check_resource_name(name, arg!(kind)).map_err(|reason| Error::ResourceRefused {
            resource: name.to_owned(),
            reason: ResourceRefusal::BadName(reason),
        })?;
        Ok(())
    })
}

#[cfg(test)]
mod tests;
