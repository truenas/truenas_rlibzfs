// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{Ioc, ObjsetStats};

use super::ZfsType;
use super::mounts::ShownOptions;
use crate::error::Error;
use crate::props::{
    Prop, PropertyType, Source, Value, ZfsProp, ZfsPropSet, ZfsProps, ZfsTypes, is_user_prop, value_source,
};

const RECVD: &str = "$recvd";

pub(crate) struct Context<'a> {
    pub(crate) name: &'a str,
    pub(crate) kind: ZfsType,
    pub(crate) head: Option<ZfsType>,
    pub(crate) stats: Option<&'a ObjsetStats>,
    pub(crate) props: Option<&'a NvList>,
    pub(crate) zplprops: Option<&'a NvList>,
    pub(crate) mount: Option<Option<&'a ShownOptions>>,
    pub(crate) altroot: Option<&'a str>,
    pub(crate) clones: Option<&'a [String]>,
    pub(crate) wanted: ZfsPropSet,
    pub(crate) user: bool,
}

#[derive(Clone, Copy, Default)]
struct Raw<'a> {
    value: Option<&'a NvValue>,
    source: Option<&'a str>,
}

const BAD: &str = "a resource property that does not have the form of its type";

fn bad(ioc: Ioc) -> Error {
    Error::BadReply { ioc, what: BAD }
}

/// The source as `get_source` reads it (`lib/libzfs/libzfs_dataset.c`).
fn source(name: &str, source: Option<&str>) -> Source {
    match source {
        None => Source::None,
        Some("") => Source::Default,
        Some(s) if s.contains(RECVD) => Source::Received,
        Some(s) if s == name => Source::Local,
        Some(s) => Source::Inherited(s.to_owned()),
    }
}

type StringAndSource<'a> = (Option<&'a str>, Option<&'a str>);

type Entries<'a> = ([Raw<'a>; ZfsProp::ALL.len()], Vec<(&'a str, Raw<'a>)>);

fn raw_entries<'a>(ioc: Ioc, list: &'a NvList) -> Result<Entries<'a>, Error> {
    let mut known = [Raw::default(); ZfsProp::ALL.len()];
    let mut user = Vec::new();
    for pair in list {
        let Some(name) = pair.name_str() else { continue };
        let NvValue::Nvlist(inner) = pair.value() else {
            return Err(bad(ioc));
        };
        let (value, src) = value_source(inner);
        let src = match src {
            None => None,
            Some(NvValue::String(s)) => Some(s.to_str().map_err(|_| bad(ioc))?),
            Some(_) => return Err(bad(ioc)),
        };
        let raw = Raw { value, source: src };
        if let Some(prop) = ZfsProp::from_name(name) {
            known[prop as usize] = raw;
        } else if is_user_prop(name) {
            user.push((name, raw));
        }
    }
    Ok((known, user))
}

fn number(ioc: Ioc, raw: Raw<'_>) -> Result<Option<(u64, Option<&str>)>, Error> {
    match raw.value {
        None => Ok(None),
        Some(NvValue::Uint64(n)) => Ok(Some((*n, raw.source))),
        Some(_) => Err(bad(ioc)),
    }
}

fn string<'a>(ioc: Ioc, raw: Raw<'a>) -> Result<Option<(&'a str, Option<&'a str>)>, Error> {
    match raw.value {
        None => Ok(None),
        Some(NvValue::String(s)) => Ok(Some((s.to_str().map_err(|_| bad(ioc))?, raw.source))),
        Some(_) => Err(bad(ioc)),
    }
}

fn typed(prop: ZfsProp, n: u64) -> Value {
    prop.desc().number_value(n)
}

/// A filesystem's mount point as `zfs_prop_get` builds it (`lib/libzfs/libzfs_dataset.c`).
pub(crate) fn mountpoint(name: &str, value: &str, source: &str, altroot: Option<&str>) -> String {
    if !value.starts_with('/') {
        return value.to_owned();
    }
    let relpath = if source == RECVD {
        ""
    } else {
        let rel = name.get(source.len()..).unwrap_or("");
        rel.strip_prefix('/').unwrap_or(rel)
    };
    let root = match altroot {
        None | Some("-" | "/") => "",
        Some(root) => root,
    };
    let value = if value == "/" && (!root.is_empty() || !relpath.is_empty()) {
        ""
    } else {
        value
    };
    if relpath.is_empty() {
        format!("{root}{value}")
    } else {
        format!("{root}{value}/{relpath}")
    }
}

/// Fills a resource's properties with the rules of `zfs_prop_get` and `get_numeric_property`
/// (`lib/libzfs/libzfs_dataset.c`).
pub(crate) fn resource_props(ioc: Ioc, cx: &Context<'_>) -> Result<ZfsProps, Error> {
    let (known, user) = match cx.props {
        Some(list) => raw_entries(ioc, list)?,
        None => ([Raw::default(); ZfsProp::ALL.len()], Vec::new()),
    };
    let mut zpl = [None; ZfsProp::ALL.len()];
    if let Some(list) = cx.zplprops {
        for pair in list {
            if let (Some(prop), NvValue::Uint64(n)) = (pair.name_str().and_then(ZfsProp::from_name), pair.value()) {
                zpl[prop as usize] = Some(*n);
            }
        }
    }
    let kernel = cx.props.is_some();
    let getnum = |prop: ZfsProp| -> Result<Option<(u64, Option<&str>)>, Error> {
        match number(ioc, known[prop as usize])? {
            Some(found) => Ok(Some(found)),
            None if kernel => Ok(Some((prop.desc().default_number, Some("")))),
            None => Ok(None),
        }
    };
    let getstr = |prop: ZfsProp| -> Result<Option<StringAndSource<'_>>, Error> {
        match string(ioc, known[prop as usize])? {
            Some((value, src)) => Ok(Some((Some(value), src))),
            None if kernel => Ok(Some((prop.desc().default_string, Some("")))),
            None => Ok(None),
        }
    };
    let head_has = |prop: ZfsProp| {
        cx.kind != ZfsType::Snapshot
            || prop.desc().types == ZfsTypes::SNAPSHOT
            || cx.head.is_none_or(|head| prop.desc().types.intersects(head.as_types()))
    };
    let stats = cx.stats;
    let mut out = ZfsProps::default();
    for prop in cx.wanted.iter() {
        if !prop.desc().types.intersects(cx.kind.as_types()) {
            continue;
        }
        let numeric = prop.desc().prop_type != PropertyType::String
            && !matches!(prop, ZfsProp::Creation | ZfsProp::RedactSnaps | ZfsProp::Clones);
        if numeric && !head_has(prop) {
            continue;
        }
        let got = |value: Value, src: Option<&str>| {
            Some(Prop {
                value,
                source: source(cx.name, src),
            })
        };
        let entry = match prop {
            ZfsProp::Type => got(Value::String(cx.kind.to_string()), None),
            ZfsProp::Creation => getnum(prop)?.and_then(|(n, src)| got(Value::Number(n), src)),
            ZfsProp::Mountpoint => match getstr(prop)? {
                Some((Some(value), src)) => {
                    let path = mountpoint(cx.name, value, src.unwrap_or(""), cx.altroot);
                    got(Value::String(path), src)
                }
                _ => None,
            },
            ZfsProp::Origin => match stats.and_then(|stats| stats.origin.as_deref()) {
                Some(origin) => got(Value::String(origin.to_owned()), None),
                None => match getstr(prop)? {
                    Some((Some(value), src)) if !value.is_empty() => got(Value::String(value.to_owned()), src),
                    Some((_, src)) => prop
                        .desc()
                        .default_string
                        .and_then(|value| got(Value::String(value.to_owned()), src)),
                    None => None,
                },
            },
            ZfsProp::RedactSnaps => match known[prop as usize].value {
                Some(NvValue::Uint64Array(guids)) => got(Value::Guids(guids.clone()), None),
                Some(_) => return Err(bad(ioc)),
                None => None,
            },
            ZfsProp::Clones => match known[prop as usize].value {
                Some(NvValue::Nvlist(clones)) if !clones.is_empty() => {
                    let names = clones
                        .iter()
                        .map(|pair| pair.name_str().map(str::to_owned).ok_or_else(|| bad(ioc)))
                        .collect::<Result<_, _>>()?;
                    got(Value::Names(names), None)
                }
                Some(NvValue::Nvlist(_)) => None,
                None => cx
                    .clones
                    .filter(|names| !names.is_empty())
                    .and_then(|names| got(Value::Names(names.to_vec()), None)),
                Some(_) => return Err(bad(ioc)),
            },
            ZfsProp::Mounted => cx
                .mount
                .and_then(|mount| got(typed(prop, u64::from(mount.is_some())), None)),
            _ if ZfsPropSet::ZPL.contains(prop) => zpl[prop as usize].and_then(|n| got(typed(prop, n), None)),
            ZfsProp::Guid if stats.is_some_and(|stats| stats.guid != 0) => {
                stats.and_then(|stats| got(Value::Number(stats.guid), None))
            }
            ZfsProp::Guid => getnum(prop)?.and_then(|(n, src)| got(Value::Number(n), src)),
            ZfsProp::Createtxg if stats.is_some_and(|stats| stats.creation_txg != 0) => {
                stats.and_then(|stats| got(Value::Number(stats.creation_txg), None))
            }
            ZfsProp::Canmount
            | ZfsProp::Volsize
            | ZfsProp::Quota
            | ZfsProp::Refquota
            | ZfsProp::Reservation
            | ZfsProp::Refreservation
            | ZfsProp::FilesystemLimit
            | ZfsProp::SnapshotLimit
            | ZfsProp::FilesystemCount
            | ZfsProp::SnapshotCount => {
                getnum(prop)?.and_then(|(n, src)| got(typed(prop, n), Some(src.unwrap_or(cx.name))))
            }
            ZfsProp::SnapshotsChanged => match getnum(prop)? {
                Some((n, src)) if n != 0 => got(Value::Number(n), src),
                _ => None,
            },
            _ => match prop.desc().prop_type {
                PropertyType::Number | PropertyType::Index => match getnum(prop)? {
                    Some((_, Some(""))) if prop.desc().readonly() && !prop.desc().setonce() => None,
                    Some((n, src)) => match cx.mount.flatten().and_then(|mount| mount.overrides(prop, n)) {
                        Some(n) => Some(Prop {
                            value: typed(prop, n),
                            source: Source::Temporary,
                        }),
                        None => got(typed(prop, n), src),
                    },
                    None => None,
                },
                PropertyType::String => match getstr(prop)? {
                    Some((Some(value), src)) => got(Value::String(value.to_owned()), src),
                    _ => None,
                },
            },
        };
        if let Some(entry) = entry {
            out.set(prop, entry);
        }
    }
    if cx.user {
        user_props(ioc, cx.name, user, &mut out)?;
    }
    Ok(out)
}

fn user_props(ioc: Ioc, resource: &str, user: Vec<(&str, Raw<'_>)>, out: &mut ZfsProps) -> Result<(), Error> {
    for (name, raw) in user {
        let Some((value, src)) = string(ioc, raw)? else {
            return Err(bad(ioc));
        };
        out.set_user(
            name.to_owned(),
            Prop {
                value: Value::String(value.to_owned()),
                source: source(resource, src),
            },
        );
    }
    Ok(())
}

/// The properties a resource received from a send stream, rendered as `zfs_prop_get_recvd` renders them through
/// `zfs_prop_get` (`lib/libzfs/libzfs_dataset.c`) for `zfs get -o received`.
pub(crate) fn received_props(ioc: Ioc, name: &str, list: &NvList, altroot: Option<&str>) -> Result<ZfsProps, Error> {
    let (known, user) = raw_entries(ioc, list)?;
    let mut out = ZfsProps::default();
    for (&prop, raw) in ZfsProp::ALL.iter().zip(known) {
        let desc = prop.desc();
        if desc.readonly() && !desc.setonce() {
            continue;
        }
        let value = match (raw.value, desc.prop_type) {
            (None, _) => continue,
            (Some(NvValue::Uint64(n)), PropertyType::Number | PropertyType::Index) => typed(prop, *n),
            (Some(NvValue::String(s)), PropertyType::String) => {
                let text = s.to_str().map_err(|_| bad(ioc))?;
                match prop {
                    ZfsProp::Mountpoint => Value::String(mountpoint(name, text, raw.source.unwrap_or(RECVD), altroot)),
                    _ => Value::String(text.to_owned()),
                }
            }
            (Some(_), _) => return Err(bad(ioc)),
        };
        out.set(
            prop,
            Prop {
                value,
                source: source(name, raw.source),
            },
        );
    }
    user_props(ioc, name, user, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests;
