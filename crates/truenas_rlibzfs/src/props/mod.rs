// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;
use std::fmt;
use std::iter;

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::Ioc;
pub use truenas_zfs_ioctl::PropertyType;

use crate::error::Error;

macro_rules! properties {
    (
        $(#[$meta:meta])*
        pub enum $prop:ident in $table:ident {
            $($variant:ident => PropDesc::new($name:literal, $($arg:expr),+ $(,)?),)+
        }
    ) => {
        $(#[$meta])*
        pub enum $prop {
            $(
                #[doc = concat!("`", $name, "`")]
                $variant,
            )+
        }

        impl $prop {
            const COUNT: usize = [$($name),+].len();

            /// Every property, in order.
            pub const ALL: [Self; $prop::COUNT] = [$(Self::$variant),+];

            /// The property with the name the kernel uses for it.
            pub fn from_name(name: &str) -> Option<Self> {
                Some(match name {
                    $($name => Self::$variant,)+
                    _ => return None,
                })
            }

            /// The property's description.
            pub fn desc(self) -> &'static PropDesc {
                &$table[self as usize]
            }

            /// The name the kernel uses for the property.
            pub fn name(self) -> &'static str {
                self.desc().name
            }
        }

        static $table: [PropDesc; $prop::COUNT] = [$(PropDesc::new($name, $($arg),+)),+];
    };
}

mod pool;
mod resource;
pub(crate) mod set;
mod sets;
mod values;
mod vdev;

pub use pool::PoolProp;
pub use resource::ZfsProp;
pub use set::{NewValue, PropertyRefusal};
pub use sets::{PoolPropSet, ZfsPropSet};
pub use vdev::VdevProp;

/// When a property can be set (`zprop_attr_t`, `include/zfs_prop.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PropAttr {
    /// It can be set at any time and is not inherited.
    Default,
    /// It cannot be set.
    Readonly,
    /// It can be set at any time and children inherit it.
    Inherit,
    /// It can be set only when the object is created, and is inherited when it is not.
    Onetime,
    /// It can be set only when the object is created, and takes its default when it is not.
    OnetimeDefault,
}

bitflags::bitflags! {
    /// The kinds of object a property applies to (`zfs_type_t`, `include/sys/fs/zfs.h`).
    #[derive(Copy, Clone, Debug, Eq, Hash, PartialEq)]
    pub struct ZfsTypes: u32 {
        /// Filesystems.
        const FILESYSTEM = 1 << 0;
        /// Snapshots.
        const SNAPSHOT = 1 << 1;
        /// Volumes.
        const VOLUME = 1 << 2;
        /// Pools.
        const POOL = 1 << 3;
        /// Bookmarks.
        const BOOKMARK = 1 << 4;
        /// Vdevs.
        const VDEV = 1 << 5;
    }
}

/// One name of an index property's value (`zprop_index_t`, `include/zfs_prop.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct IndexValue {
    /// The name.
    pub name: &'static str,
    /// The number the kernel stores.
    pub value: u64,
}

/// A property as the ZFS tree registers it (`zprop_desc_t`, `include/zfs_prop.h`; `module/zcommon/zfs_prop.c` and
/// `module/zcommon/zpool_prop.c`).
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct PropDesc {
    /// The name the kernel uses.
    pub name: &'static str,
    /// How the value is typed.
    pub prop_type: PropertyType,
    /// The default of a number or index property, which for an index property is the number of a value.
    pub default_number: u64,
    /// The default of a string property, if it has one.
    pub default_string: Option<&'static str>,
    /// When the property can be set.
    pub attr: PropAttr,
    /// The kinds of object it applies to.
    pub types: ZfsTypes,
    pub(crate) visible: bool,
    /// The names of an index property's values. A number can have more than one name, and the first is the one the
    /// tools print.
    pub values: &'static [IndexValue],
}

impl PropDesc {
    #[allow(clippy::too_many_arguments)]
    const fn new(
        name: &'static str,
        prop_type: PropertyType,
        default_number: u64,
        default_string: Option<&'static str>,
        attr: PropAttr,
        types: ZfsTypes,
        visible: bool,
        values: &'static [IndexValue],
    ) -> Self {
        Self {
            name,
            prop_type,
            default_number,
            default_string,
            attr,
            types,
            visible,
            values,
        }
    }

    /// The name the tools print for an index value, which is its first name (`zprop_index_to_string`,
    /// `module/zcommon/zprop_common.c`).
    pub fn index_name(&self, value: u64) -> Option<&'static str> {
        self.values
            .iter()
            .find(|index| index.value == value)
            .map(|index| index.name)
    }

    /// The number of an index value's name.
    pub fn index_value(&self, name: &str) -> Option<u64> {
        self.values
            .iter()
            .find(|index| index.name == name)
            .map(|index| index.value)
    }

    /// Whether the property cannot be set once the object exists (`zfs_prop_readonly`).
    pub const fn readonly(&self) -> bool {
        matches!(
            self.attr,
            PropAttr::Readonly | PropAttr::Onetime | PropAttr::OnetimeDefault
        )
    }

    /// Whether the property can be set only when the object is created (`zfs_prop_setonce`).
    pub const fn setonce(&self) -> bool {
        matches!(self.attr, PropAttr::Onetime | PropAttr::OnetimeDefault)
    }

    /// Whether children inherit the property (`zfs_prop_inheritable`).
    pub const fn inheritable(&self) -> bool {
        matches!(self.attr, PropAttr::Inherit | PropAttr::Onetime)
    }

    pub(crate) fn number_value(&self, n: u64) -> Value {
        match self.prop_type {
            PropertyType::Index => Value::Index(n, self.index_name(n)),
            PropertyType::Number | PropertyType::String => Value::Number(n),
        }
    }
}

/// A property enum of one class: [`ZfsProp`], [`PoolProp`] or [`VdevProp`].
pub trait Property: Copy + Eq + fmt::Debug + 'static + private::Sealed {
    /// Every property of the class, in order.
    fn all() -> &'static [Self];
    /// The property with the name the kernel uses for it.
    fn from_name(name: &str) -> Option<Self>;
    /// The property's description.
    fn desc(self) -> &'static PropDesc;
    /// The position of the property in [`Property::all`].
    fn index(self) -> usize;
}

mod private {
    pub trait Sealed {}
}

macro_rules! property {
    ($($t:ident),*) => {$(
        impl private::Sealed for $t {}
        impl Property for $t {
            fn all() -> &'static [Self] {
                &Self::ALL
            }
            fn from_name(name: &str) -> Option<Self> {
                $t::from_name(name)
            }
            fn desc(self) -> &'static PropDesc {
                $t::desc(self)
            }
            fn index(self) -> usize {
                self as usize
            }
        }
        impl fmt::Display for $t {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.name())
            }
        }
        impl AsRef<str> for $t {
            fn as_ref(&self) -> &str {
                self.name()
            }
        }
    )*};
}

property!(ZfsProp, PoolProp, VdevProp);

/// Where a property's value comes from (`zprop_source_t`, `include/sys/fs/zfs.h`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// The value is a statistic or is fixed, so it has no source.
    None,
    /// The property's default, because nothing set it.
    Default,
    /// Set for as long as the pool is imported or the filesystem is mounted.
    Temporary,
    /// Set on the object itself.
    Local,
    /// Inherited from the named resource. Pools name no resource, so theirs is empty.
    Inherited(String),
    /// Received in a send stream.
    Received,
}

/// A property's value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Value {
    /// The value of a number property.
    Number(u64),
    /// The value of an index property, with its name from [`PropDesc::index_name`], or `None` when the property's
    /// table has no name for it.
    Index(u64, Option<&'static str>),
    /// The value of a string property.
    String(String),
    /// The names of a snapshot's clones (`clones`).
    Names(Vec<String>),
    /// The GUIDs of the snapshots that a resource was redacted with (`redact_snaps`).
    Guids(Vec<u64>),
}

impl Value {
    /// The number of a number or index value.
    pub fn as_number(&self) -> Option<u64> {
        match *self {
            Self::Number(n) | Self::Index(n, _) => Some(n),
            _ => None,
        }
    }

    /// The text of a string value, or the name of an index value.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            Self::Index(_, name) => *name,
            _ => None,
        }
    }
}

/// A property's value and where it comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Prop {
    /// The value.
    pub value: Value,
    /// Where it comes from.
    pub source: Source,
}

/// The properties of one object: those of its class that it has, and the user properties set on it or inherited.
#[derive(Clone, PartialEq, Eq)]
pub struct Props<P> {
    slots: [u8; 128],
    known: Vec<Entry<P>>,
    user: BTreeMap<String, Prop>,
}

// `repr(C)` keeps the value at the start of the entry, so that the copies a clone makes into it are aligned.
#[derive(Clone, PartialEq, Eq)]
#[repr(C)]
struct Entry<P> {
    value: Prop,
    prop: P,
}

/// The properties of a resource.
pub type ZfsProps = Props<ZfsProp>;
/// The properties of a pool.
pub type PoolProps = Props<PoolProp>;
/// The properties of a vdev.
pub type VdevProps = Props<VdevProp>;

impl<P: Property> Default for Props<P> {
    fn default() -> Self {
        Self {
            slots: [0; 128],
            known: Vec::new(),
            user: BTreeMap::new(),
        }
    }
}

impl<P: Property> fmt::Debug for Props<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Props")
            .field("known", &fmt::from_fn(|f| f.debug_map().entries(self.iter()).finish()))
            .field("user", &self.user)
            .finish()
    }
}

impl<P: Property> Props<P> {
    /// The property, if the object has it.
    pub fn get(&self, prop: P) -> Option<&Prop> {
        let at = usize::from(self.slots[prop.index()]).checked_sub(1)?;
        Some(&self.known[at].value)
    }

    /// The number of a number or index property.
    pub fn number(&self, prop: P) -> Option<u64> {
        self.get(prop).and_then(|prop| prop.value.as_number())
    }

    /// The text of a string property, or the name of an index property's value.
    pub fn string(&self, prop: P) -> Option<&str> {
        self.get(prop).and_then(|prop| prop.value.as_str())
    }

    /// Each property the object has, in the order of the class.
    pub fn iter(&self) -> impl Iterator<Item = (P, &Prop)> {
        self.known.iter().map(|entry| (entry.prop, &entry.value))
    }

    /// The user properties, whose names hold a colon, by name. Their values are strings.
    pub fn user(&self) -> &BTreeMap<String, Prop> {
        &self.user
    }

    pub(crate) fn set(&mut self, prop: P, value: Prop) {
        match usize::from(self.slots[prop.index()]).checked_sub(1) {
            Some(at) => self.known[at].value = value,
            None => {
                debug_assert!(self.known.last().is_none_or(|last| last.prop.index() < prop.index()));
                self.known.push(Entry { value, prop });
                self.slots[prop.index()] = self.known.len() as u8;
            }
        }
    }

    pub(crate) fn set_user(&mut self, name: String, value: Prop) {
        self.user.insert(name, value);
    }

    pub(crate) fn keep(&mut self, keep: impl Fn(P) -> bool, user: bool) {
        self.known.retain(|entry| keep(entry.prop));
        self.slots = [0; 128];
        for (at, entry) in self.known.iter().enumerate() {
            self.slots[entry.prop.index()] = at as u8 + 1;
        }
        if !user {
            self.user.clear();
        }
    }
}

/// Whether a name is a user property's (`zfs_prop_user`, `module/zcommon/zfs_prop.c`).
pub(crate) fn is_user_prop(name: &str) -> bool {
    name.contains(':')
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"-_.:".contains(&c))
}

#[derive(Clone, Copy)]
enum KernelSource {
    None,
    Default,
    Temporary,
    Local,
    Inherited,
    Received,
}

/// The source of a pool's or vdev's property, which the kernel sends as a `zprop_source_t` number.
fn kernel_source(ioc: Ioc, value: Option<&NvValue>) -> Result<KernelSource, Error> {
    match value {
        None | Some(NvValue::Uint64(1)) => Ok(KernelSource::None),
        Some(NvValue::Uint64(2)) => Ok(KernelSource::Default),
        Some(NvValue::Uint64(4)) => Ok(KernelSource::Temporary),
        Some(NvValue::Uint64(8)) => Ok(KernelSource::Local),
        Some(NvValue::Uint64(16)) => Ok(KernelSource::Inherited),
        Some(NvValue::Uint64(32)) => Ok(KernelSource::Received),
        Some(_) => Err(bad_prop(ioc)),
    }
}

impl Source {
    fn from_kernel(source: KernelSource) -> Self {
        match source {
            KernelSource::None => Source::None,
            KernelSource::Default => Source::Default,
            KernelSource::Temporary => Source::Temporary,
            KernelSource::Local => Source::Local,
            KernelSource::Inherited => Source::Inherited(String::new()),
            KernelSource::Received => Source::Received,
        }
    }
}

/// The properties in `lists`, a later list's winning, with the default of each property of the class that they leave
/// out and `skip` does not name, as `zpool_get_prop_int`, `zpool_get_prop_string` and `zpool_get_vdev_prop_value`
/// give the default of one the kernel did not list (`lib/libzfs/libzfs_pool.c`).
pub(crate) fn kernel_props<P: Property>(ioc: Ioc, lists: &[NvList], skip: &[P]) -> Result<Props<P>, Error> {
    let mut found: [Option<(&NvValue, Option<&NvValue>)>; 128] = [None; 128];
    let mut out = Props::default();
    for list in lists {
        for pair in list {
            let Some(name) = pair.name_str() else { continue };
            let NvValue::Nvlist(inner) = pair.value() else {
                return Err(bad_prop(ioc));
            };
            let (value, source) = value_source(inner);
            if let Some(prop) = P::from_name(name) {
                found[prop.index()] = Some((value.ok_or_else(|| bad_prop(ioc))?, source));
                continue;
            }
            let source = Source::from_kernel(kernel_source(ioc, source)?);
            if is_user_prop(name) {
                let Some(NvValue::String(s)) = value else {
                    return Err(bad_prop(ioc));
                };
                let value = Value::String(s.to_str().map_err(|_| bad_prop(ioc))?.to_owned());
                out.set_user(name.to_owned(), Prop { value, source });
            }
        }
    }
    out.known.reserve(P::all().len());
    for &prop in P::all() {
        let desc = prop.desc();
        let (value, source) = match found[prop.index()] {
            Some((value, source)) => {
                let value = match (value, desc.prop_type) {
                    (NvValue::Uint64(n), PropertyType::Index | PropertyType::Number) => RawValue::Number(*n),
                    (NvValue::String(s), _) => RawValue::Text(s.to_str().map_err(|_| bad_prop(ioc))?),
                    _ => return Err(bad_prop(ioc)),
                };
                (value, kernel_source(ioc, source)?)
            }
            None if skip.contains(&prop) => continue,
            None => match (desc.prop_type, desc.default_string) {
                (PropertyType::String, None) => continue,
                (PropertyType::String, Some(s)) => (RawValue::Text(s), KernelSource::Default),
                (PropertyType::Number | PropertyType::Index, _) => {
                    (RawValue::Number(desc.default_number), KernelSource::Default)
                }
            },
        };
        // `once_with` builds the entry after the capacity check, so the entry is written in place and not copied.
        // The closure captures only `Copy` values so that its state stays in registers.
        out.known.extend(iter::once_with(|| Entry {
            value: Prop {
                value: value.value(desc),
                source: Source::from_kernel(source),
            },
            prop,
        }));
        out.slots[prop.index()] = out.known.len() as u8;
    }
    Ok(out)
}

#[derive(Clone, Copy)]
enum RawValue<'a> {
    Number(u64),
    Text(&'a str),
}

impl RawValue<'_> {
    fn value(self, desc: &PropDesc) -> Value {
        match self {
            RawValue::Number(n) => desc.number_value(n),
            RawValue::Text(s) => Value::String(s.to_owned()),
        }
    }
}

fn bad_prop(ioc: Ioc) -> Error {
    Error::BadReply {
        ioc,
        what: "a property that does not decode",
    }
}

pub(crate) fn prop_value<'a>(props: &'a NvList, name: &str) -> Option<&'a NvValue> {
    match props.get(name)? {
        NvValue::Nvlist(prop) => prop.get("value"),
        _ => None,
    }
}

pub(crate) fn prop_number(props: &NvList, name: &str) -> Option<u64> {
    match prop_value(props, name)? {
        NvValue::Uint64(n) => Some(*n),
        _ => None,
    }
}

pub(crate) fn prop_string<'a>(props: &'a NvList, name: &str) -> Option<&'a str> {
    match prop_value(props, name)? {
        NvValue::String(s) => s.to_str().ok(),
        _ => None,
    }
}

pub(crate) fn value_source(list: &NvList) -> (Option<&NvValue>, Option<&NvValue>) {
    let (mut value, mut source) = (None, None);
    for pair in list {
        match pair.name().to_bytes() {
            b"value" => value = Some(pair.value()),
            b"source" => source = Some(pair.value()),
            _ => {}
        }
    }
    (value, source)
}

#[cfg(test)]
pub(crate) mod tests;
