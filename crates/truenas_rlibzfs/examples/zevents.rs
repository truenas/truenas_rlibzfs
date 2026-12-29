// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Prints the kernel's ZFS events as `zpool events` does: `zevents [-f] [-v]`.
//!
//! `-f` waits for the events after the newest, and `-v` prints each event's pairs, whose numbers it does not name as
//! `zpool events -v` does for a vdev's state or an I/O's flags. It needs root, and shows times in UTC.

use std::error::Error;
use std::process::ExitCode;

use truenas_rlibzfs::Zfs;
use truenas_rlibzfs::truenas_nvpair::{NvList, NvValue};

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// An event's time as `zpool events` shows it (`zpool_do_events_short`, `cmd/zpool/zpool_main.c`). The date comes
/// from the days since the epoch by Howard Hinnant's `civil_from_days`.
fn time((seconds, nanoseconds): (i64, i64)) -> String {
    let (days, of_day) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{} {day:>2} {year} {:02}:{:02}:{:02}.{nanoseconds:09}",
        MONTHS[(month - 1) as usize],
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60
    )
}

fn hex<T: std::fmt::LowerHex>(items: &[T]) -> String {
    items.iter().map(|n| format!("{n:#x} ")).collect()
}

fn text(value: &NvValue) -> String {
    match value {
        NvValue::Boolean => "1".to_owned(),
        NvValue::BooleanValue(b) => u8::from(*b).to_string(),
        NvValue::Byte(n) | NvValue::Uint8(n) => format!("{n:#x}"),
        NvValue::Int8(n) => format!("{n:#x}"),
        NvValue::Int16(n) => format!("{n:#x}"),
        NvValue::Uint16(n) => format!("{n:#x}"),
        NvValue::Int32(n) => format!("{n:#x}"),
        NvValue::Uint32(n) => format!("{n:#x}"),
        NvValue::Int64(n) | NvValue::Hrtime(n) => format!("{n:#x}"),
        NvValue::Uint64(n) => format!("{n:#x}"),
        NvValue::Double(n) => format!("{n}"),
        NvValue::String(s) => format!("\"{}\"", s.to_string_lossy()),
        NvValue::ByteArray(a) | NvValue::Uint8Array(a) => hex(a),
        NvValue::Int8Array(a) => hex(a),
        NvValue::Int16Array(a) => hex(a),
        NvValue::Uint16Array(a) => hex(a),
        NvValue::Int32Array(a) => hex(a),
        NvValue::Uint32Array(a) => hex(a),
        NvValue::Int64Array(a) => hex(a),
        NvValue::Uint64Array(a) => hex(a),
        NvValue::StringArray(a) => a.iter().map(|s| format!("\"{}\" ", s.to_string_lossy())).collect(),
        other => format!("{other:?}"),
    }
}

/// Prints a list's pairs indented by `depth` (`zpool_do_events_nvprint`, `cmd/zpool/zpool_main.c`).
fn print_list(list: &NvList, depth: usize) {
    for pair in list {
        let name = pair.name().to_string_lossy();
        print!("{:depth$}{name} = ", "");
        match pair.value() {
            NvValue::Nvlist(inner) => {
                println!("(embedded nvlist)");
                print_list(inner, depth + 8);
                print!("{:depth$}(end {name})", "");
            }
            NvValue::NvlistArray(items) => {
                println!("({} embedded nvlists)", items.len());
                for (i, inner) in items.iter().enumerate() {
                    println!("{:depth$}{name}[{i}] = (embedded nvlist)", "");
                    print_list(inner, depth + 8);
                    println!("{:depth$}(end {name}[{i}])", "");
                }
                print!("{:depth$}(end {name})", "");
            }
            value => print!("{}", text(value)),
        }
        println!();
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let (mut follow, mut verbose) = (false, false);
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-f" => follow = true,
            "-v" => verbose = true,
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    let zfs = Zfs::open()?;
    let mut events = zfs.events()?;
    events.set_blocking(follow);
    println!("{:<30} CLASS", "TIME");
    for event in events {
        let event = event?;
        if event.dropped > 0 {
            println!("dropped {} events", event.dropped);
        }
        println!("{} {}", time(event.time), event.class);
        if verbose {
            print_list(&event.list, 8);
            println!();
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("zevents: {e}");
            ExitCode::FAILURE
        }
    }
}
