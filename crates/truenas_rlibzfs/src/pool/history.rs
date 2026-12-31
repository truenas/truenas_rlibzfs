// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvFlags, NvList, NvPair, NvValue};
use truenas_zfs_ioctl::{HistoryReader, PoolHistoryArgs as RawPoolHistoryArgs};

use crate::error::Error;
use crate::zfs::Zfs;

/// A record of a pool's history, which the kernel logs for each command a ZFS tool runs, for each change it makes
/// itself and for each ioctl it logs (`spa_history_log_sync`, `module/zfs/spa_history.c`). A field is `None` when
/// the record lacks it.
#[cfg_attr(not(feature = "__exhaustive"), non_exhaustive)]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryRecord {
    /// When, in seconds since the epoch (`history time`).
    pub time: Option<u64>,
    /// The command line of a command (`history command`).
    pub command: Option<String>,
    /// The user ID of the caller (`history who`).
    pub who: Option<u64>,
    /// The host's name (`history hostname`).
    pub host: Option<String>,
    /// The zone's name (`history zone`).
    pub zone: Option<String>,
    /// The transaction group of a change (`history txg`).
    pub txg: Option<u64>,
    /// The number of a change that a release before feature flags logged (`history internal event`).
    pub internal_event: Option<u64>,
    /// What a change did (`history internal str`).
    pub internal_str: Option<String>,
    /// The name of a change (`internal_name`).
    pub internal_name: Option<String>,
    /// The resource a change was made to (`dsname`).
    pub resource: Option<String>,
    /// That resource's object number (`dsid`).
    pub resource_id: Option<u64>,
    /// The name of a logged ioctl (`ioctl`).
    pub ioctl: Option<String>,
    /// The argument list of a logged ioctl (`in_nvl`).
    pub input: Option<NvList>,
    /// The output list of a logged ioctl (`out_nvl`).
    pub output: Option<NvList>,
    /// The packed size of an output list too large to log (`out_size`).
    pub output_size: Option<i64>,
    /// The error number of a logged ioctl that failed (`errno`).
    pub errno: Option<i64>,
    /// How long a logged ioctl took, in nanoseconds (`elapsed_ns`).
    pub elapsed_ns: Option<i64>,
    /// The pairs with a name this crate does not know, with an unexpected type, with a string that is not UTF-8, or
    /// that repeat a name whose field an earlier pair filled.
    pub other: NvList,
}

impl HistoryRecord {
    fn new(list: NvList) -> Self {
        let flags = list.flags();
        Self::of_pairs(list, flags)
    }

    /// The record that an event tells of, whose pairs have other names than in the history
    /// (`spa_history_log_notify`, `module/zfs/spa_history.c`).
    pub(crate) fn of_event(event: &NvList) -> Self {
        let is_of_record = |pair: &&NvPair| pair.name().to_bytes().starts_with(b"history_");
        Self::of_pairs(event.iter().filter(is_of_record).cloned(), event.flags())
    }

    fn of_pairs(pairs: impl IntoIterator<Item = NvPair>, flags: NvFlags) -> Self {
        let mut out = Self {
            other: NvList::with_flags(flags),
            ..Self::default()
        };
        for pair in pairs {
            let slot = match pair.name().to_bytes() {
                b"history time" | b"history_time" => Slot::Number(&mut out.time),
                b"history command" | b"history_command" => Slot::Text(&mut out.command),
                b"history who" | b"history_who" => Slot::Number(&mut out.who),
                b"history hostname" | b"history_hostname" => Slot::Text(&mut out.host),
                b"history zone" | b"history_zone" => Slot::Text(&mut out.zone),
                b"history txg" | b"history_txg" => Slot::Number(&mut out.txg),
                b"history internal event" | b"history_internal_event" => Slot::Number(&mut out.internal_event),
                b"history internal str" | b"history_internal_str" => Slot::Text(&mut out.internal_str),
                b"internal_name" | b"history_internal_name" => Slot::Text(&mut out.internal_name),
                b"dsname" | b"history_dsname" => Slot::Text(&mut out.resource),
                b"dsid" | b"history_dsid" => Slot::Number(&mut out.resource_id),
                b"ioctl" | b"history_ioctl" => Slot::Text(&mut out.ioctl),
                b"in_nvl" => Slot::List(&mut out.input),
                b"out_nvl" => Slot::List(&mut out.output),
                b"out_size" => Slot::Signed(&mut out.output_size),
                b"errno" => Slot::Signed(&mut out.errno),
                b"elapsed_ns" => Slot::Signed(&mut out.elapsed_ns),
                _ => Slot::Other,
            };
            if let Some(pair) = slot.fill(pair) {
                out.other.extend([pair]);
            }
        }
        out
    }
}

enum Slot<'a> {
    Number(&'a mut Option<u64>),
    Signed(&'a mut Option<i64>),
    Text(&'a mut Option<String>),
    List(&'a mut Option<NvList>),
    Other,
}

impl Slot<'_> {
    fn fill(self, pair: NvPair) -> Option<NvPair> {
        match (self, pair.value()) {
            (Self::Number(field), &NvValue::Uint64(n)) if field.is_none() => *field = Some(n),
            (Self::Signed(field), &NvValue::Int64(n)) if field.is_none() => *field = Some(n),
            (Self::Text(field), NvValue::String(s)) if field.is_none() && s.to_str().is_ok() => {
                if let (_, NvValue::String(s)) = pair.into_parts() {
                    *field = s.into_string().ok();
                }
            }
            (Self::List(field), NvValue::Nvlist(_)) if field.is_none() => {
                if let (_, NvValue::Nvlist(list)) = pair.into_parts() {
                    *field = Some(list);
                }
            }
            _ => return Some(pair),
        }
        None
    }
}

/// What [`Zfs::pool_history`] lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolHistoryArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// Where in the history to start: 0, or an offset [`History::offset`] returned. A pool keeps only the latest
    /// records past those of its creation, so the first record may come after it.
    pub offset: u64,
    /// Lists the internal records too, which are those without a [`HistoryRecord::command`], as `zpool history -i`
    /// does.
    pub include_internal: bool,
}

/// The records of a pool's history, oldest first, from [`Zfs::pool_history`].
///
/// It reads the history a buffer at a time as `zpool_get_history` does (`lib/libzfs/libzfs_pool.c`), through
/// [`HistoryReader`]. It ends after the first error.
#[derive(Debug)]
pub struct History<'a> {
    reader: HistoryReader<'a>,
    include_internal: bool,
}

impl History<'_> {
    /// The offset in the history of the first record not yet read, from which a later read can go on with
    /// [`PoolHistoryArgs::offset`].
    pub fn offset(&self) -> u64 {
        self.reader.offset()
    }
}

impl Iterator for History<'_> {
    type Item = Result<HistoryRecord, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let include_internal = self.include_internal;
        let listed = |record: &Result<NvList, _>| match record {
            Ok(list) => include_internal || list.contains("history command"),
            Err(_) => true,
        };
        Some(self.reader.find(listed)?.map(HistoryRecord::new).map_err(Error::from))
    }
}

impl Zfs {
    /// The records of a pool's history, oldest first, from [`PoolHistoryArgs::offset`] on (`ZFS_IOC_POOL_GET_HISTORY`).
    /// They are the commands, as `zpool history` shows them, unless [`PoolHistoryArgs::include_internal`] asks for the
    /// rest.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::pool_history`](truenas_zfs_ioctl::ZfsDevice::pool_history).
    pub fn pool_history(&self, args: &PoolHistoryArgs<'_>) -> Result<History<'_>, Error> {
        let raw = RawPoolHistoryArgs {
            pool: args.pool,
            offset: args.offset,
        };
        Ok(History {
            reader: self.device().pool_history(&raw)?,
            include_internal: args.include_internal,
        })
    }
}

/// Entry points for the targets in `fuzz/`.
#[cfg(feature = "__fuzz")]
pub mod fuzz {
    use truenas_nvpair::NvList;

    use super::HistoryRecord;

    /// Splits a list into a record's fields as a read of the history does.
    pub fn record(list: NvList) -> HistoryRecord {
        HistoryRecord::new(list)
    }
}

#[cfg(test)]
mod tests;
