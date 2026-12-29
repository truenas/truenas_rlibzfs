// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;

use truenas_nvpair::NvList;

use super::{PropDesc, Property, PropertyType, Value, is_user_prop};
use crate::error::Error;
use crate::resource::ZfsType;
use crate::zfs::log::{Json, json_object};

/// The longest name a user property can have, plus one (`ZAP_MAXNAMELEN`, `include/sys/zap.h`).
const ZAP_MAXNAMELEN: usize = 256;
/// What the kernel appends to a property's name to mark it inherited (`ZPROP_INHERIT_SUFFIX`,
/// `module/zfs/dsl_prop.c`).
const INHERIT_SUFFIX: &str = "$inherit";
/// The longest text libzfs takes for a property, plus one (`ZFS_MAXPROPLEN`, `include/libzfs.h`).
pub(crate) const ZFS_MAXPROPLEN: usize = 8192;

/// A property's new value.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NewValue {
    /// The number of a number property as the kernel keeps it, such as a size in bytes, or the number of an index
    /// property's value. A reservation of 0 is none. A `quota`, `refquota` or pool's `dedup_table_quota` of 0 is
    /// refused, as libzfs refuses it. Their none is set as `none`. A `filesystem_limit` or `snapshot_limit` of 0
    /// allows no more, since theirs is `u64::MAX`.
    Number(u64),
    /// The text of a string property or of a user property, or the name of an index property's value, such as
    /// `lz4` or `off`. A number property takes `none` as libzfs does, which is `u64::MAX` for `filesystem_limit` and
    /// `snapshot_limit` and 0 for the others, and a pool's `dedup_table_quota` takes `auto`, which is `u64::MAX`.
    Text(String),
}

impl From<u64> for NewValue {
    fn from(n: u64) -> Self {
        Self::Number(n)
    }
}

impl From<&str> for NewValue {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for NewValue {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

/// `on` or `off`, the names libzfs gives the two values of a property such as `atime` or `readonly`.
impl From<bool> for NewValue {
    fn from(on: bool) -> Self {
        Self::Text(if on { "on" } else { "off" }.to_owned())
    }
}

/// The value read, to set it as it is, such as on another resource. A number or index value is its number, and a
/// string value its text. A `quota`, `refquota` or `dedup_table_quota` of none reads as 0. A set refuses 0 for them,
/// so their none is set as `none`.
impl TryFrom<&Value> for NewValue {
    /// [`PropertyRefusal::Readonly`] for the clones of a snapshot or the snapshots a resource was redacted with,
    /// which no call sets.
    type Error = PropertyRefusal;

    fn try_from(value: &Value) -> Result<Self, Self::Error> {
        match value {
            Value::Number(n) | Value::Index(n, _) => Ok(Self::Number(*n)),
            Value::String(text) => Ok(Self::Text(text.clone())),
            Value::Names(_) | Value::Guids(_) => Err(PropertyRefusal::Readonly),
        }
    }
}

/// Why a property was refused before anything was sent to the kernel, in [`Error::PropertyRefused`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub enum PropertyRefusal {
    /// No property of the class has the name, and it is not a user property's name: one with a colon, of lowercase
    /// letters, digits and `-_.:`, and shorter than 256 bytes.
    Unknown,
    /// The property cannot be set.
    Readonly,
    /// The property can be set only when its resource or pool is created. The encryption key's properties change
    /// with a new key.
    CreationOnly,
    /// The property is not inherited, so it can be cleared only to take its received value, and `volsize` and
    /// `version` not even so.
    NotInherited,
    /// The pool property can be set only when the pool is imported.
    ImportOnly,
    /// The property does not apply to this kind of resource. Snapshots take only user properties.
    NotFor(ZfsType),
    /// The property takes a number.
    NeedsNumber,
    /// The property takes text.
    NeedsText,
    /// The index property has no value of this name or number.
    NoSuchValue,
    /// The text is longer than libzfs reads back for a property.
    TooLong,
    /// The value breaks a rule of the property that the kernel does not check.
    BadValue(&'static str),
    /// The `recordsize` or `volblocksize` is larger than the pool's largest block, which is 128 KiB without the
    /// `large_blocks` feature.
    BlockTooLarge {
        /// The pool's largest block, in bytes.
        largest: u64,
    },
    /// The property is given by another field of the arguments: a volume's `volsize` by its size, the properties
    /// of a new encryption root's key by its encryption, and a received clone's `origin` by its origin.
    GivenByArgs,
    /// The property comes with the stream of a receive, which `volsize` and `version` take as they are.
    FromStream,
    /// The encryption property cannot be set or excluded for a raw stream, which carries the encryption it was
    /// sent with.
    NotForRaw,
    /// The encryption property can only be excluded for an incremental stream, which adds to what is encrypted
    /// already.
    NotForIncremental,
    /// The user property's name is longer than 247 bytes, too long for the kernel to mark it inherited, which it
    /// does under the name with `$inherit` added, and fails to do in a way that stops the pool
    /// (`dsl_prop_set_sync_impl`, `module/zfs/dsl_prop.c`).
    TooLongToInherit,
}

impl fmt::Display for PropertyRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => f.write_str("is not a property"),
            Self::Readonly => f.write_str("is read-only"),
            Self::CreationOnly => f.write_str("can be set only at creation"),
            Self::NotInherited => f.write_str("cannot be inherited"),
            Self::ImportOnly => f.write_str("can be set only at import"),
            Self::NotFor(kind) => write!(f, "does not apply to a {kind}"),
            Self::NeedsNumber => f.write_str("takes a number"),
            Self::NeedsText => f.write_str("takes text"),
            Self::NoSuchValue => f.write_str("has no such value"),
            Self::TooLong => f.write_str("takes no value that long"),
            Self::BadValue(rule) => f.write_str(rule),
            Self::BlockTooLarge { largest } => write!(f, "must be at most {largest}, the pool's largest block"),
            Self::GivenByArgs => f.write_str("is given by a field of the arguments of its own"),
            Self::FromStream => f.write_str("comes with the stream"),
            Self::NotForRaw => f.write_str("cannot be set or excluded for a raw stream"),
            Self::NotForIncremental => f.write_str("cannot be set for an incremental stream"),
            Self::TooLongToInherit => f.write_str("is too long a name for the kernel to mark inherited"),
        }
    }
}

pub(crate) fn refused(property: &str, reason: PropertyRefusal) -> Error {
    Error::PropertyRefused {
        property: property.to_owned(),
        reason,
    }
}

pub(crate) fn is_user_name(name: &str) -> bool {
    is_user_prop(name) && name.len() < ZAP_MAXNAMELEN
}

pub(crate) fn is_inheritable_user_name(name: &str) -> bool {
    is_user_name(name) && name.len() + INHERIT_SUFFIX.len() < ZAP_MAXNAMELEN
}

/// Whether the kernel can store a received value of the property and still read the properties of its resource. It
/// stores one whose name with `$inherit` is too long, and then fails every read of the resource's properties with
/// `ENAMETOOLONG`, since each read looks the name with `$inherit` up (`dsl_prop_set_sync_impl` and
/// `dsl_prop_get_all_impl`, `module/zfs/dsl_prop.c`).
pub(crate) fn is_receivable_name(name: &str) -> bool {
    name.len() + INHERIT_SUFFIX.len() < ZAP_MAXNAMELEN
}

pub(crate) fn encode<P: Property>(prop: P, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    let desc = prop.desc();
    if desc.setonce() {
        return Err(PropertyRefusal::CreationOnly);
    }
    if desc.readonly() {
        return Err(PropertyRefusal::Readonly);
    }
    encode_value(desc, value)
}

pub(crate) fn encode_new<P: Property>(prop: P, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    let desc = prop.desc();
    if desc.readonly() && !desc.setonce() {
        return Err(PropertyRefusal::Readonly);
    }
    encode_value(desc, value)
}

fn encode_value(desc: &PropDesc, value: NewValue) -> Result<NewValue, PropertyRefusal> {
    match (desc.prop_type, value) {
        (PropertyType::Number, NewValue::Number(0))
            if matches!(desc.name, "quota" | "refquota" | "dedup_table_quota") =>
        {
            Err(PropertyRefusal::BadValue("must be none rather than 0 for no quota"))
        }
        (PropertyType::Number, NewValue::Number(n)) => Ok(NewValue::Number(n)),
        (PropertyType::Number, NewValue::Text(text)) if text == "none" => Ok(NewValue::Number(match desc.name {
            "filesystem_limit" | "snapshot_limit" => u64::MAX,
            _ => 0,
        })),
        (PropertyType::Number, NewValue::Text(text)) if text == "auto" && desc.name == "dedup_table_quota" => {
            Ok(NewValue::Number(u64::MAX))
        }
        (PropertyType::Number, NewValue::Text(text)) if text == "auto" && desc.name == "refreservation" => {
            Ok(NewValue::Text(text))
        }
        (PropertyType::Index, NewValue::Text(name)) => desc
            .index_value(&name)
            .map(NewValue::Number)
            .ok_or(PropertyRefusal::NoSuchValue),
        (PropertyType::Index, NewValue::Number(n)) => desc
            .index_name(n)
            .map(|_| NewValue::Number(n))
            .ok_or(PropertyRefusal::NoSuchValue),
        (PropertyType::String, NewValue::Text(text)) => text_value(text, Some(ZFS_MAXPROPLEN)),
        (PropertyType::Number, NewValue::Text(_)) => Err(PropertyRefusal::NeedsNumber),
        (PropertyType::String, NewValue::Number(_)) => Err(PropertyRefusal::NeedsText),
    }
}

pub(crate) fn text_value(value: impl Into<NewValue>, limit: Option<usize>) -> Result<NewValue, PropertyRefusal> {
    match value.into() {
        NewValue::Number(_) => Err(PropertyRefusal::NeedsText),
        NewValue::Text(text) if text.contains('\0') => Err(PropertyRefusal::BadValue("holds a NUL byte")),
        NewValue::Text(text) if limit.is_some_and(|limit| text.len() >= limit) => Err(PropertyRefusal::TooLong),
        text => Ok(text),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Changes(Vec<(String, NewValue, Option<String>)>);

fn shown<P: Property>(name: &str, value: &NewValue) -> String {
    match value {
        NewValue::Text(text) => text.clone(),
        NewValue::Number(n) => P::from_name(name)
            .filter(|prop| prop.desc().prop_type == PropertyType::Index)
            .and_then(|prop| prop.desc().index_name(*n))
            .map_or_else(|| n.to_string(), str::to_owned),
    }
}

impl Changes {
    pub(crate) fn put(&mut self, name: &str, value: NewValue) {
        self.put_shown(name, value, None);
    }

    /// Puts the value that the caller's `given` became, which a history line shows as it was given, as
    /// truenas_pylibzfs logs the text it was given rather than what libzfs made of it.
    pub(crate) fn put_given<P: Property>(&mut self, name: &str, value: NewValue, given: &NewValue) {
        self.put_shown(name, value, Some(shown::<P>(name, given)));
    }

    fn put_shown(&mut self, name: &str, value: NewValue, given: Option<String>) {
        match self.0.iter_mut().find(|(n, ..)| n == name) {
            Some(slot) => (slot.1, slot.2) = (value, given),
            None => self.0.push((name.to_owned(), value, given)),
        }
    }

    pub(crate) fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(name, ..)| name.as_str())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn shown<P: Property>(&self) -> String {
        json_object(self.shown_pairs::<P>())
    }

    pub(crate) fn shown_pairs<P: Property>(&self) -> impl Iterator<Item = (&str, Json)> {
        self.0.iter().map(|(name, value, given)| {
            let text = given.clone().unwrap_or_else(|| shown::<P>(name, value));
            (name.as_str(), Json::Text(text))
        })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &NewValue)> {
        self.0.iter().map(|(name, value, _)| (name.as_str(), value))
    }

    pub(crate) fn get(&self, name: &str) -> Option<&NewValue> {
        self.0.iter().find(|(n, ..)| n == name).map(|(_, value, _)| value)
    }

    pub(crate) fn remove(&mut self, name: &str) -> Option<NewValue> {
        let at = self.0.iter().position(|(n, ..)| n == name)?;
        Some(self.0.remove(at).1)
    }

    pub(crate) fn to_nvlist(&self) -> Result<NvList, Error> {
        let mut list = NvList::new();
        for (name, value, _) in &self.0 {
            let added = match value {
                NewValue::Number(n) => list.push(name, *n),
                NewValue::Text(text) => list.push_string(name, text),
            };
            added.map_err(|_| refused(name, PropertyRefusal::BadValue("holds a NUL byte")))?;
        }
        Ok(list)
    }
}
