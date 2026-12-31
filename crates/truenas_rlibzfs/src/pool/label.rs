// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;

use truenas_nvpair::{NvList, NvValue};
use truenas_ros::sync_fs::{AtFlags, StatxMask, statx};

use super::config::{PoolState, Vdev};
use super::vdevs::{block_attribute, is_block_device};
use crate::error::Error;

/// How many labels a device has, two at its start and two at its end (`VDEV_LABELS`, `include/sys/vdev_impl.h`).
const LABELS: u64 = 4;
/// `sizeof (vdev_label_t)`, which the labels at the end are aligned to.
const LABEL_SIZE: u64 = 256 << 10;
/// Where a label's configuration starts, after its padding and boot area (`VDEV_SKIP_SIZE`).
const CONFIG_START: u64 = 16 << 10;
/// `sizeof (vdev_phys_t)`: a packed configuration and its checksum.
const CONFIG_SIZE: usize = 112 << 10;
/// `sizeof (zio_eck_t)`.
const CHECKSUM_SIZE: usize = 40;
/// Where the header of a cache device starts (`VDEV_LABEL_START_SIZE`).
const CACHE_HEADER_START: u64 = 4 << 20;
/// The first bytes of a cache device's header (`L2ARC_DEV_HDR_MAGIC`, `include/sys/arc_impl.h`).
const CACHE_HEADER_MAGIC: u64 = 0x5a46_5343_4143_4845;
/// The alignment of memory, offsets and sizes that reads and writes with `O_DIRECT` keep to.
const BLOCK: usize = 4096;

const POOL_STATE_SPARE: u64 = 3;
const POOL_STATE_L2CACHE: u64 = 4;

/// A label that ZFS wrote to a device, which says what the device is part of (`vdev_config_generate` and
/// `vdev_aux_label_generate`, `module/zfs/vdev_label.c`). It is as old as the last change of the pool's
/// configuration that reached the device, so a device that was unplugged may say what is no longer so.
///
/// A hot spare or cache device says no more than its GUID, its state, the version, its paths and, for a cache device,
/// its ashift. A field that the label lacks, or holds as another type than ZFS writes, is `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct VdevLabel {
    /// The device's GUID.
    pub guid: u64,
    /// The pool's state when the label was written, or [`PoolState::Spare`] or [`PoolState::L2cache`] for a hot spare
    /// or cache device.
    pub state: PoolState,
    /// How many of the device's four labels hold the GUID.
    pub copies: usize,
    /// The pool's on-disk version, 5000 once it has feature flags.
    pub version: Option<u64>,
    /// The pool's name.
    pub pool: Option<String>,
    /// The pool's GUID.
    pub pool_guid: Option<u64>,
    /// The transaction group the label was written in.
    pub txg: Option<u64>,
    /// The id of the host that had the pool imported.
    pub hostid: Option<u64>,
    /// The name of the host that had the pool imported.
    pub hostname: Option<String>,
    /// The pool's `comment` property.
    pub comment: Option<String>,
    /// The pool's `compatibility` property.
    pub compatibility: Option<String>,
    /// The GUID of the top-level vdev that the device is part of.
    pub top_guid: Option<u64>,
    /// How many top-level vdevs the pool has, with the holes that removed ones left.
    pub vdev_children: Option<u64>,
    /// The top-level vdev that the device is part of.
    pub vdev_tree: Option<Vdev>,
    /// The path of a hot spare or cache device. That of any other device is in [`VdevLabel::vdev_tree`].
    pub path: Option<PathBuf>,
    /// The device id of a hot spare or cache device.
    pub devid: Option<OsString>,
    /// The physical path of a hot spare or cache device.
    pub phys_path: Option<OsString>,
    /// The ashift of a cache device.
    pub ashift: Option<u64>,
}

impl VdevLabel {
    fn new(label: &NvList, copies: usize) -> Option<Self> {
        let number = |name| label.lookup::<u64>(name).ok();
        let bytes = |name| match label.get(name) {
            Some(NvValue::String(text)) => Some(OsStr::from_bytes(text.to_bytes()).to_owned()),
            _ => None,
        };
        let text = |name| bytes(name).map(|text| text.to_string_lossy().into_owned());
        Some(Self {
            guid: number("guid")?,
            state: PoolState::from_code(number("state")?),
            copies,
            version: number("version"),
            pool: text("name"),
            pool_guid: number("pool_guid"),
            txg: number("txg"),
            hostid: number("hostid"),
            hostname: text("hostname"),
            comment: text("comment"),
            compatibility: text("compatibility"),
            top_guid: number("top_guid"),
            vdev_children: number("vdev_children"),
            vdev_tree: match label.get("vdev_tree") {
                Some(NvValue::Nvlist(top)) => Vdev::of_label(top),
                _ => None,
            },
            path: bytes("path").map(PathBuf::from),
            devid: bytes("devid"),
            phys_path: bytes("phys_path"),
            ashift: number("ashift"),
        })
    }
}

/// Reads the label of a device, a block device or a file open for reading, or `None` when it is part of no pool. It is
/// the first of the device's four labels that can be unpacked and holds what ZFS writes in one, as `zpool_read_label`
/// finds it (`lib/libzutil/zutil_import.c`), and its checksum is not checked. A device of a destroyed pool has a label
/// that says so in [`VdevLabel::state`]. A device that was detached or removed from its pool has none.
///
/// ZFS writes to a block device past the page cache, which may hold an older label, so open one with `O_DIRECT`.
///
/// # Errors
///
/// [`Error::Label`] when the size of the device cannot be read, and when no label was found but one of the four places
/// could not be read.
pub fn read_vdev_label(device: impl AsFd) -> Result<Option<VdevLabel>, Error> {
    let found = open_device(device).and_then(|(file, size)| first_label(&file, size));
    let found = found.map_err(Error::Label)?;
    Ok(found.and_then(|(label, copies)| VdevLabel::new(&label, copies)))
}

/// Clears the labels of a device, a block device or a file open for reading and writing, so that no pool is found on
/// it, and returns how many of its four labels it cleared. As `zpool_clear_label` does (`lib/libzfs/libzfs_import.c`),
/// it writes zeros over the configuration and the uberblocks of each label that holds what ZFS writes in one, that of
/// a detached device included, and over the header of a cache device, and leaves anything else on the device as it is.
/// It then waits until the device has written them.
///
/// It does not check whether a pool uses the device. The kernel refuses to open a block device of an imported pool
/// with `O_EXCL`. ZFS writes to a block device past the page cache, which may hold an older label, so open one with
/// `O_DIRECT`.
///
/// # Errors
///
/// [`Error::Label`] with the first error of a label that could not be read or cleared, once each of the others has been
/// tried, and when the size of the device cannot be read.
pub fn clear_vdev_label(device: impl AsFd) -> Result<usize, Error> {
    open_device(device)
        .and_then(|(file, size)| clear_labels(&file, size))
        .map_err(Error::Label)
}

fn open_device(device: impl AsFd) -> io::Result<(File, u64)> {
    let file = File::from(device.as_fd().try_clone_to_owned()?);
    let size = device_size(&file)?;
    Ok((file, size))
}

/// The size of a block device or file, and 0 for anything else, which has no labels.
pub(crate) fn device_size(file: &File) -> io::Result<u64> {
    const SECTOR: u64 = 512;
    let stat = statx(file, "", AtFlags::AT_EMPTY_PATH, StatxMask::TYPE | StatxMask::SIZE)?;
    if stat.is_regular() {
        return Ok(stat.size());
    }
    if !is_block_device(&stat) {
        return Ok(0);
    }
    let raw = stat.raw();
    let sectors = block_attribute(raw.stx_rdev_major, raw.stx_rdev_minor, "size")?;
    let sectors = sectors.trim_end().parse::<u64>().map_err(io::Error::other)?;
    Ok(sectors.saturating_mul(SECTOR))
}

/// Where the labels of a device of `size` bytes start (`vdev_label_offset`, `module/zfs/vdev_label.c`).
fn label_starts(size: u64) -> impl Iterator<Item = u64> {
    let size = size - size % LABEL_SIZE;
    let labels = if size < LABELS * LABEL_SIZE { 0 } else { LABELS };
    (0..labels).map(move |label| {
        let from_end = if label < LABELS / 2 {
            0
        } else {
            size - LABELS * LABEL_SIZE
        };
        from_end + label * LABEL_SIZE
    })
}

/// The first label of a device that says what the device is part of, and how many of its labels have the same GUID.
pub(crate) fn first_label(file: &File, size: u64) -> io::Result<Option<(NvList, usize)>> {
    let mut found: Option<(u64, NvList, usize)> = None;
    let mut failed = None;
    let mut room = Room::new(CONFIG_SIZE);
    for start in label_starts(size) {
        let label = match read_label(file, start, &mut room) {
            Ok(label) => label,
            Err(e) => {
                failed.get_or_insert(e);
                continue;
            }
        };
        let Some((guid, label)) = label.and_then(|label| Some((written_guid(&label)?, label))) else {
            continue;
        };
        match &mut found {
            Some((first, _, copies)) => *copies += usize::from(*first == guid),
            None => found = Some((guid, label, 1)),
        }
    }
    match (found, failed) {
        (Some((_, label, copies)), _) => Ok(Some((label, copies))),
        (None, Some(e)) => Err(e),
        (None, None) => Ok(None),
    }
}

fn read_label(file: &File, start: u64, room: &mut Room) -> io::Result<Option<NvList>> {
    let room = room.bytes();
    file.read_exact_at(room, start + CONFIG_START)?;
    Ok(NvList::unpack(&room[..CONFIG_SIZE - CHECKSUM_SIZE])
        .ok()
        .filter(|label| label_state(label).is_some()))
}

/// The state of a label that has a GUID and a state that ZFS writes.
fn label_state(label: &NvList) -> Option<u64> {
    let number = |name| label.lookup::<u64>(name).ok();
    number("guid").filter(|&guid| guid != 0)?;
    number("state").filter(|&state| state <= POOL_STATE_L2CACHE)
}

/// Whether the label is that of a hot spare or cache device, which names no pool.
pub(crate) fn is_aux(label: &NvList) -> bool {
    matches!(label_state(label), Some(POOL_STATE_SPARE | POOL_STATE_L2CACHE))
}

/// The GUID of a label, unless it has no transaction group, as the one that a device gets before its pool is created
/// (`vdev_label_init`, `module/zfs/vdev_label.c`).
fn written_guid(label: &NvList) -> Option<u64> {
    let number = |name| label.lookup::<u64>(name).ok();
    if !is_aux(label) {
        number("txg").filter(|&txg| txg != 0)?;
    }
    number("guid")
}

fn clear_labels(file: &File, size: u64) -> io::Result<usize> {
    let mut cleared = 0;
    let mut cache = false;
    let mut failed = None;
    let mut room = Room::new(CONFIG_SIZE);
    let zeros = Room::new((LABEL_SIZE - CONFIG_START) as usize);
    let mut clear = |start| -> io::Result<()> {
        if let Some(label) = read_label(file, start, &mut room)? {
            cache |= label_state(&label) == Some(POOL_STATE_L2CACHE);
            file.write_all_at(zeros.as_bytes(), start + CONFIG_START)?;
            cleared += 1;
        }
        Ok(())
    };
    for start in label_starts(size) {
        if let Err(e) = clear(start) {
            failed.get_or_insert(e);
        }
    }
    if cache && let Err(e) = clear_cache_header(file) {
        failed.get_or_insert(e);
    }
    if cleared > 0
        && let Err(e) = file.sync_data()
    {
        failed.get_or_insert(e);
    }
    failed.map_or(Ok(cleared), Err)
}

/// Clears the header that a cache device's contents are found by, if it is there and not something written since.
fn clear_cache_header(file: &File) -> io::Result<()> {
    let mut room = Room::new(BLOCK);
    file.read_exact_at(room.bytes(), CACHE_HEADER_START)?;
    let magic = CACHE_HEADER_MAGIC.to_ne_bytes();
    let swapped = CACHE_HEADER_MAGIC.swap_bytes().to_ne_bytes();
    if room.as_bytes().starts_with(&magic) || room.as_bytes().starts_with(&swapped) {
        room.bytes().fill(0);
        file.write_all_at(room.as_bytes(), CACHE_HEADER_START)?;
    }
    Ok(())
}

/// Zeroed memory that a descriptor opened with `O_DIRECT` can read into and write from.
struct Room {
    memory: Vec<u8>,
    start: usize,
    len: usize,
}

impl Room {
    fn new(len: usize) -> Self {
        let memory = vec![0; len + BLOCK];
        let start = memory.as_ptr().addr().wrapping_neg() % BLOCK;
        Self { memory, start, len }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.memory[self.start..][..self.len]
    }

    fn bytes(&mut self) -> &mut [u8] {
        &mut self.memory[self.start..][..self.len]
    }
}

#[cfg(test)]
mod tests;
