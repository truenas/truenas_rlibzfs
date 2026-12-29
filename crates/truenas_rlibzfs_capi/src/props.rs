// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! The properties of resources, pools and vdevs.

use std::ffi::{CStr, c_char};
use std::mem::MaybeUninit;
use std::ptr;

use truenas_rlibzfs::{Error, NewValue, Prop, Property, PropertyRefusal, Props, Source, Value};

use crate::RLIBZFS_NONE;
use crate::block::Arena;
use crate::call::{Fail, pointer};
use crate::give::{Give, GiveStruct, array};
use crate::take::{Take, arg};

/// How a value is typed.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_value_type {
    /// A number, in `number`.
    RLIBZFS_VALUE_TYPE_NUMBER = 1,
    /// One of the values of an index property. `number` has its number and `text` its name, which is NULL when the
    /// property has no name for the number.
    RLIBZFS_VALUE_TYPE_INDEX = 2,
    /// Text, in `text`.
    RLIBZFS_VALUE_TYPE_STRING = 3,
    /// Names, in `names`: a snapshot's clones.
    RLIBZFS_VALUE_TYPE_NAMES = 4,
    /// GUIDs, in `guids`: those of the snapshots that a resource was redacted with.
    RLIBZFS_VALUE_TYPE_GUIDS = 5,
}

/// Where the value of a property comes from.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum rlibzfs_source {
    /// The value is a statistic or is fixed, so it has no source.
    RLIBZFS_SOURCE_NONE = 0,
    /// Nothing set the property.
    RLIBZFS_SOURCE_DEFAULT = 1,
    /// It is set for as long as the pool is imported or the filesystem is mounted.
    RLIBZFS_SOURCE_TEMPORARY = 2,
    /// It is set on the object itself.
    RLIBZFS_SOURCE_LOCAL = 3,
    /// It is inherited from the resource in `source_name`.
    RLIBZFS_SOURCE_INHERITED = 4,
    /// It was received in a send stream.
    RLIBZFS_SOURCE_RECEIVED = 5,
}

/// A property that an object has.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_prop {
    /// The name.
    pub name: *const c_char,
    /// How the value is typed, which says where it is.
    pub value_type: rlibzfs_value_type,
    /// The value of a number or index property, or `RLIBZFS_NONE`.
    pub number: u64,
    /// The value of a string property, the name of an index property's value, or NULL.
    pub text: *const c_char,
    /// The names of a value that is a list of them.
    pub names: *const *const c_char,
    /// How many there are.
    pub num_names: usize,
    /// The GUIDs of a value that is a list of them.
    pub guids: *const u64,
    /// How many there are.
    pub num_guids: usize,
    /// Where the value comes from.
    pub source: rlibzfs_source,
    /// The resource that the property is inherited from, or NULL. It is empty for a pool's or vdev's.
    pub source_name: *const c_char,
}

impl Give for (&str, &Prop) {
    type C = rlibzfs_prop;

    fn give(&self, arena: &mut Arena) -> rlibzfs_prop {
        let (name, Prop { value, source }) = self;
        let mut prop = rlibzfs_prop {
            name: name.give(arena),
            value_type: rlibzfs_value_type::RLIBZFS_VALUE_TYPE_NUMBER,
            number: RLIBZFS_NONE,
            text: ptr::null(),
            names: ptr::null(),
            num_names: 0,
            guids: ptr::null(),
            num_guids: 0,
            source: rlibzfs_source::RLIBZFS_SOURCE_NONE,
            source_name: ptr::null(),
        };
        match value {
            Value::Number(number) => prop.number = *number,
            Value::Index(number, name) => {
                prop.value_type = rlibzfs_value_type::RLIBZFS_VALUE_TYPE_INDEX;
                prop.number = *number;
                prop.text = name.give(arena);
            }
            Value::String(text) => {
                prop.value_type = rlibzfs_value_type::RLIBZFS_VALUE_TYPE_STRING;
                prop.text = text.give(arena);
            }
            Value::Names(names) => {
                prop.value_type = rlibzfs_value_type::RLIBZFS_VALUE_TYPE_NAMES;
                (prop.names, prop.num_names) = array(names, arena);
            }
            Value::Guids(guids) => {
                prop.value_type = rlibzfs_value_type::RLIBZFS_VALUE_TYPE_GUIDS;
                (prop.guids, prop.num_guids) = array(guids, arena);
            }
        }
        prop.source = match source {
            Source::None => rlibzfs_source::RLIBZFS_SOURCE_NONE,
            Source::Default => rlibzfs_source::RLIBZFS_SOURCE_DEFAULT,
            Source::Temporary => rlibzfs_source::RLIBZFS_SOURCE_TEMPORARY,
            Source::Local => rlibzfs_source::RLIBZFS_SOURCE_LOCAL,
            Source::Inherited(from) => {
                prop.source_name = from.give(arena);
                rlibzfs_source::RLIBZFS_SOURCE_INHERITED
            }
            Source::Received => rlibzfs_source::RLIBZFS_SOURCE_RECEIVED,
        };
        prop
    }
}

/// The properties of an object: those that ZFS defines, in its order, and then the user properties, whose names hold a
/// colon.
#[repr(C)]
#[derive(Debug)]
pub struct rlibzfs_props {
    /// The properties.
    pub items: *const rlibzfs_prop,
    /// How many there are.
    pub count: usize,
}

impl<P: Property> Give for Props<P> {
    type C = rlibzfs_props;

    fn give(&self, arena: &mut Arena) -> rlibzfs_props {
        let native = self.iter().map(|(prop, value)| (prop.desc().name, value));
        let user = self.user().iter().map(|(name, value)| (name.as_str(), value));
        let (items, count) = array(native.chain(user), arena);
        rlibzfs_props { items, count }
    }
}

impl<P: Property> GiveStruct for Props<P> {}

/// The property with the name, or NULL when the object has none or it was not asked for. NULL has no properties.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rlibzfs_find_prop(props: *const rlibzfs_props, name: *const c_char) -> *const rlibzfs_prop {
    // SAFETY: the caller keeps the header's rules.
    pointer(|| unsafe {
        let _: &str = arg!(name);
        let Some(props) = props.as_ref().filter(|props| props.count > 0) else {
            return Ok(None);
        };
        let items = std::slice::from_raw_parts(props.items, props.count);
        let found = items
            .iter()
            .find(|prop| CStr::from_ptr(prop.name) == CStr::from_ptr(name));
        Ok(found.map(|prop| ptr::from_ref(prop).cast_mut()))
    })
}

/// The set of properties that a read is to return.
///
/// # Safety
///
/// `props` points to `num_props` strings, or can be NULL when there is none.
pub(crate) unsafe fn prop_set<P: Property, S: FromIterator<P>>(
    props: *const *const c_char,
    num_props: usize,
    all_props: MaybeUninit<bool>,
) -> Result<S, Fail> {
    // SAFETY: as the caller says.
    let (all, names): (bool, Vec<&str>) = unsafe { (arg!(all_props), arg!(props, num_props)) };
    if all {
        return Ok(P::all().iter().copied().collect());
    }
    let known = |name: &str| {
        P::from_name(name).ok_or_else(|| {
            Fail::Library(Error::PropertyRefused {
                property: name.to_owned(),
                reason: PropertyRefusal::Unknown,
            })
        })
    };
    names.into_iter().map(known).collect()
}

/// A property to set, with its value either in `text` or in `number`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct rlibzfs_new_prop {
    /// The name of the property. That of a user property holds a colon. It has to be given.
    pub name: *const c_char,
    /// The value as text: that of a string or user property, the name of an index property's value, such as `lz4` or
    /// `off`, or `none` for a number property that takes it. NULL when the value is in `number`.
    pub text: *const c_char,
    /// The value of a number property, which for a size is in bytes, or the number of an index property's value.
    pub number: u64,
}

impl<'a> Take<(&'a str, NewValue)> for rlibzfs_new_prop {
    unsafe fn take(self) -> Result<(&'a str, NewValue), Fail> {
        let Self { name, text, number } = self;
        // SAFETY: as the caller says.
        let (name, text): (&str, Option<&str>) = unsafe { (arg!(name), arg!(text)) };
        Ok((name, text.map_or(NewValue::Number(number), NewValue::from)))
    }
}

#[cfg(test)]
mod tests;
