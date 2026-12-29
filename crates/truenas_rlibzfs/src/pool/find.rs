// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::unix::ffi::OsStrExt;

use crate::pool::config::{PoolConfig, Vdev};

/// The directories a device's short name is looked for in, in order (`zpool_default_import_path`,
/// `lib/libzutil/os/linux/zutil_import_os.c`).
pub(crate) const SEARCH_DIRS: [&str; 9] = [
    "/dev/disk/by-vdev",
    "/dev/mapper",
    "/dev/disk/by-partlabel",
    "/dev/disk/by-partuuid",
    "/dev/disk/by-label",
    "/dev/disk/by-uuid",
    "/dev/disk/by-id",
    "/dev/disk/by-path",
    "/dev",
];

#[derive(Debug)]
pub(crate) struct Found<'a> {
    pub(crate) vdev: &'a Vdev,
    pub(crate) top: &'a Vdev,
    /// Whether it was found among the hot spares that are not in use.
    pub(crate) spare: bool,
    pub(crate) cache: bool,
    pub(crate) log: bool,
}

enum Search<'a> {
    Guid(u64),
    Type(&'a str),
    Path(&'a str),
}

/// Finds the vdev that `name` names, as `zpool_find_vdev` does. `ZPOOL_IMPORT_PATH` is not read.
pub(crate) fn find_vdev<'a>(config: &'a PoolConfig, name: &'a str) -> Option<Found<'a>> {
    let guid = strtoull(name, 0);
    let search = if guid.value != 0 && guid.end == name.len() {
        Search::Guid(guid.value)
    } else if is_interior(name) {
        Search::Type(name)
    } else {
        Search::Path(name)
    };
    let root = &config.vdev_tree;
    if matches(root, &search)? {
        return Some(Found {
            vdev: root,
            top: root,
            spare: false,
            cache: false,
            log: false,
        });
    }
    for top in &root.children {
        if let Some(vdev) = find_under(top, &search)? {
            return Some(Found {
                vdev,
                top,
                spare: false,
                cache: false,
                log: top.is_log,
            });
        }
    }
    for (aux, spare) in [(&config.spares, true), (&config.l2cache, false)] {
        for vdev in aux {
            if let Some(found) = find_under(vdev, &search)? {
                return Some(Found {
                    vdev: found,
                    top: vdev,
                    spare,
                    cache: !spare,
                    log: false,
                });
            }
        }
    }
    None
}

/// `None` ends the search, as a `raidz` or `draid` name whose parity is not one digit from 1 to 3 does.
fn find_under<'a>(vdev: &'a Vdev, search: &Search<'_>) -> Option<Option<&'a Vdev>> {
    if matches(vdev, search)? {
        return Some(Some(vdev));
    }
    for child in &vdev.children {
        if let Some(found) = find_under(child, search)? {
            return Some(Some(found));
        }
    }
    Some(None)
}

/// Whether `vdev` is the one searched for, as `vdev_to_nvlist_iter` decides it.
fn matches(vdev: &Vdev, search: &Search<'_>) -> Option<bool> {
    match *search {
        Search::Guid(guid) => Some(vdev.guid == guid),
        Search::Type(name) => type_matches(vdev, name),
        Search::Path(name) => Some(vdev.path.as_ref().is_some_and(|path| {
            let path = path.as_os_str().as_bytes();
            path_matches(name.as_bytes(), path, vdev.whole_disk) || name.as_bytes() == path
        })),
    }
}

/// `zpool_vdev_is_interior`.
fn is_interior(name: &str) -> bool {
    ["raidz", "spare", "replacing", "root", "mirror"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
        || (name.starts_with("draid") && !is_draid_spare(name))
}

/// `zpool_is_draid_spare`.
pub(crate) fn is_draid_spare(name: &str) -> bool {
    let Some(mut rest) = name.strip_prefix("draid") else {
        return false;
    };
    for at in 0..3 {
        if at > 0 {
            match rest.strip_prefix('-') {
                Some(after) => rest = after,
                None => return false,
            }
        }
        match strtoull(rest, 10).end {
            0 => return false,
            end => rest = &rest[end..],
        }
    }
    true
}

fn type_matches(vdev: &Vdev, name: &str) -> Option<bool> {
    let Some((mut kind, index)) = name.rsplit_once('-') else {
        return Some(false);
    };
    if kind.starts_with("draid")
        && let Some((head, _)) = kind.split_once(':')
    {
        kind = head;
    }
    if !kind.starts_with(vdev.vdev_type.as_str()) {
        return Some(false);
    }
    if (kind.starts_with("raidz") || kind.starts_with("draid")) && kind.len() != 5 {
        let parity = kind.as_bytes()[5].wrapping_sub(b'0');
        if !(1..=3).contains(&parity) || kind.len() != 6 {
            return None;
        }
        if vdev.nparity != Some(u64::from(parity)) {
            return Some(false);
        }
    }
    Some(strtoull(index, 10).value == vdev.id)
}

/// `zfs_strcmp_pathname` (`lib/libzutil/zutil_device_path.c`).
fn path_matches(name: &[u8], path: &[u8], whole_disk: bool) -> bool {
    let mut normal = Vec::with_capacity(path.len() + 1);
    for part in path.split(|&b| b == b'/').filter(|part| !part.is_empty()) {
        normal.push(b'/');
        normal.extend_from_slice(part);
    }
    let candidate = |dir: Option<&str>| {
        let mut full = Vec::new();
        if let Some(dir) = dir {
            full.extend_from_slice(dir.as_bytes());
            full.push(b'/');
        }
        full.extend_from_slice(name);
        if whole_disk {
            append_partition(&mut full);
        }
        full == normal
    };
    if name.first() == Some(&b'/') {
        candidate(None)
    } else {
        SEARCH_DIRS.iter().any(|dir| candidate(Some(dir)))
    }
}

/// `zfs_append_partition` (`lib/libzutil/os/linux/zutil_device_path_os.c`).
fn append_partition(path: &mut Vec<u8>) {
    if path.starts_with(b"/dev/disk") || path.starts_with(b"/dev/zvol") {
        path.extend_from_slice(b"-part1");
    } else if path.last().is_some_and(u8::is_ascii_digit) {
        path.extend_from_slice(b"p1");
    } else {
        path.push(b'1');
    }
}

pub(crate) struct Parsed {
    pub(crate) value: u64,
    pub(crate) end: usize,
}

pub(crate) fn strtoull(text: &str, base: u32) -> Parsed {
    let bytes = text.as_bytes();
    let mut at = bytes
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r'))
        .unwrap_or(bytes.len());
    let negative = match bytes.get(at) {
        Some(b'-') => {
            at += 1;
            true
        }
        Some(b'+') => {
            at += 1;
            false
        }
        _ => false,
    };
    let hex = bytes.get(at) == Some(&b'0')
        && matches!(bytes.get(at + 1), Some(b'x' | b'X'))
        && bytes.get(at + 2).is_some_and(u8::is_ascii_hexdigit);
    let base = match base {
        0 if hex => 16,
        0 if bytes.get(at) == Some(&b'0') => 8,
        0 => 10,
        base => base,
    };
    if base == 16 && hex {
        at += 2;
    }
    let start = at;
    let mut value: u64 = 0;
    let mut overflow = false;
    while let Some(digit) = bytes.get(at).and_then(|&b| char::from(b).to_digit(base)) {
        match value
            .checked_mul(u64::from(base))
            .and_then(|v| v.checked_add(u64::from(digit)))
        {
            Some(next) => value = next,
            None => overflow = true,
        }
        at += 1;
    }
    if at == start {
        return Parsed { value: 0, end: 0 };
    }
    let value = match (overflow, negative) {
        (true, _) => u64::MAX,
        (false, true) => value.wrapping_neg(),
        (false, false) => value,
    };
    Parsed { value, end: at }
}

#[cfg(test)]
mod tests;
