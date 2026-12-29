// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvValue;
use truenas_zfs_ioctl::Ioc;

use super::config::{bad, num};
use crate::error::Error;

/// How the I/Os of a vdev queue, how long they take and how large they are, as `zpool iostat` shows them with `-q`,
/// `-l`, `-w` and `-r` (`vdev_stat_ex_t`, `include/sys/fs/zfs.h`). Those of a vdev with children are the sums of its
/// devices'.
///
/// The queues are as they were when the kernel answered. The histograms count each I/O that succeeded since the pool
/// was imported, so those of an interval are the differences of two answers. In a histogram of times, entry `i` counts
/// the I/Os that took at least 2^`i` nanoseconds and less than 2^(`i` + 1), and in one of sizes, those of as many
/// bytes. The first entry also counts what is smaller and the last what is larger.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct VdevIoStats {
    /// Synchronous reads.
    pub sync_read: IoClassStats,
    /// Synchronous writes.
    pub sync_write: IoClassStats,
    /// Asynchronous reads.
    pub async_read: IoClassStats,
    /// Asynchronous writes.
    pub async_write: IoClassStats,
    /// The I/Os of scrubs and resilvers.
    pub scrub: IoClassStats,
    /// Trims.
    pub trim: IoClassStats,
    /// The I/Os of sequential rebuilds.
    pub rebuild: IoClassStats,
    /// Reads by the time from when they were queued until they were done.
    pub read_total_wait: Vec<u64>,
    /// Writes by the time from when they were queued until they were done.
    pub write_total_wait: Vec<u64>,
    /// Reads by the time that the device took.
    pub read_disk_wait: Vec<u64>,
    /// Writes by the time that the device took.
    pub write_disk_wait: Vec<u64>,
}

/// The I/Os of a class that ZFS queues apart from the others (`zio_priority_t`, `include/sys/fs/zfs.h`), with
/// histograms as in [`VdevIoStats`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
pub struct IoClassStats {
    /// How many wait in the queue.
    pub pending: u64,
    /// How many the device works on.
    pub active: u64,
    /// I/Os by the time that they waited in the queue.
    pub queue_wait: Vec<u64>,
    /// I/Os that were issued on their own, by size.
    pub individual_sizes: Vec<u64>,
    /// I/Os that the queue put together from several, by size.
    pub aggregated_sizes: Vec<u64>,
}

impl VdevIoStats {
    pub(super) fn new(ioc: Ioc, value: &NvValue) -> Result<Self, Error> {
        let NvValue::Nvlist(list) = value else {
            return Err(bad(ioc));
        };
        let histogram = |value: &NvValue| match value {
            NvValue::Uint64Array(counts) => Ok(counts.clone()),
            _ => Err(bad(ioc)),
        };
        let mut stats = Self::default();
        for pair in list {
            let value = pair.value();
            match pair.name().to_bytes() {
                b"vdev_sync_r_active_queue" => stats.sync_read.active = num(ioc, value)?,
                b"vdev_sync_w_active_queue" => stats.sync_write.active = num(ioc, value)?,
                b"vdev_async_r_active_queue" => stats.async_read.active = num(ioc, value)?,
                b"vdev_async_w_active_queue" => stats.async_write.active = num(ioc, value)?,
                b"vdev_async_scrub_active_queue" => stats.scrub.active = num(ioc, value)?,
                b"vdev_async_trim_active_queue" => stats.trim.active = num(ioc, value)?,
                b"vdev_rebuild_active_queue" => stats.rebuild.active = num(ioc, value)?,
                b"vdev_sync_r_pend_queue" => stats.sync_read.pending = num(ioc, value)?,
                b"vdev_sync_w_pend_queue" => stats.sync_write.pending = num(ioc, value)?,
                b"vdev_async_r_pend_queue" => stats.async_read.pending = num(ioc, value)?,
                b"vdev_async_w_pend_queue" => stats.async_write.pending = num(ioc, value)?,
                b"vdev_async_scrub_pend_queue" => stats.scrub.pending = num(ioc, value)?,
                b"vdev_async_trim_pend_queue" => stats.trim.pending = num(ioc, value)?,
                b"vdev_rebuild_pend_queue" => stats.rebuild.pending = num(ioc, value)?,
                b"vdev_tot_r_lat_histo" => stats.read_total_wait = histogram(value)?,
                b"vdev_tot_w_lat_histo" => stats.write_total_wait = histogram(value)?,
                b"vdev_disk_r_lat_histo" => stats.read_disk_wait = histogram(value)?,
                b"vdev_disk_w_lat_histo" => stats.write_disk_wait = histogram(value)?,
                b"vdev_sync_r_lat_histo" => stats.sync_read.queue_wait = histogram(value)?,
                b"vdev_sync_w_lat_histo" => stats.sync_write.queue_wait = histogram(value)?,
                b"vdev_async_r_lat_histo" => stats.async_read.queue_wait = histogram(value)?,
                b"vdev_async_w_lat_histo" => stats.async_write.queue_wait = histogram(value)?,
                b"vdev_scrub_histo" => stats.scrub.queue_wait = histogram(value)?,
                b"vdev_trim_histo" => stats.trim.queue_wait = histogram(value)?,
                b"vdev_rebuild_histo" => stats.rebuild.queue_wait = histogram(value)?,
                b"vdev_sync_ind_r_histo" => stats.sync_read.individual_sizes = histogram(value)?,
                b"vdev_sync_ind_w_histo" => stats.sync_write.individual_sizes = histogram(value)?,
                b"vdev_async_ind_r_histo" => stats.async_read.individual_sizes = histogram(value)?,
                b"vdev_async_ind_w_histo" => stats.async_write.individual_sizes = histogram(value)?,
                b"vdev_ind_scrub_histo" => stats.scrub.individual_sizes = histogram(value)?,
                b"vdev_ind_trim_histo" => stats.trim.individual_sizes = histogram(value)?,
                b"vdev_ind_rebuild_histo" => stats.rebuild.individual_sizes = histogram(value)?,
                b"vdev_sync_agg_r_histo" => stats.sync_read.aggregated_sizes = histogram(value)?,
                b"vdev_sync_agg_w_histo" => stats.sync_write.aggregated_sizes = histogram(value)?,
                b"vdev_async_agg_r_histo" => stats.async_read.aggregated_sizes = histogram(value)?,
                b"vdev_async_agg_w_histo" => stats.async_write.aggregated_sizes = histogram(value)?,
                b"vdev_agg_scrub_histo" => stats.scrub.aggregated_sizes = histogram(value)?,
                b"vdev_agg_trim_histo" => stats.trim.aggregated_sizes = histogram(value)?,
                b"vdev_agg_rebuild_histo" => stats.rebuild.aggregated_sizes = histogram(value)?,
                _ => {}
            }
        }
        Ok(stats)
    }
}

#[cfg(test)]
mod tests;
