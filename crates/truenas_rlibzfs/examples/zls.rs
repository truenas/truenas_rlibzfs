// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Lists resources as `zfs list -r` does: `zls [-H] [-p] [-s] [RESOURCE...]`.
//!
//! It lists each resource with every filesystem and volume beneath it, or every pool's. `-H` prints rows split by
//! tabs without the header, `-p` exact numbers, and `-s` the snapshots too.

mod common;

use std::cmp::Ordering;
use std::error::Error;
use std::process::ExitCode;

use common::nicenum;
use truenas_rlibzfs::{Resource, WalkResourcesArgs, Zfs, ZfsProp, ZfsPropSet};

const HEADER: [&str; 5] = ["NAME", "USED", "AVAIL", "REFER", "MOUNTPOINT"];

const COLUMNS: ZfsPropSet = ZfsPropSet::of(&[
    ZfsProp::Used,
    ZfsProp::Available,
    ZfsProp::Referenced,
    ZfsProp::Mountpoint,
]);

#[derive(Default)]
struct Options {
    scripted: bool,
    exact: bool,
    snapshots: bool,
    roots: Vec<String>,
}

fn options() -> Result<Options, String> {
    let mut out = Options::default();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-H" => out.scripted = true,
            "-p" => out.exact = true,
            "-s" => out.snapshots = true,
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag}")),
            _ => out.roots.push(arg),
        }
    }
    Ok(out)
}

/// The order of `zfs list` (`zfs_compare`, `cmd/zfs/zfs_iter.c`).
fn order(a: &Resource, b: &Resource) -> Ordering {
    fn key(d: &Resource) -> (&str, bool, u64) {
        let (resource, snapshot) = d.name().split_once('@').unwrap_or((d.name(), ""));
        (resource, !snapshot.is_empty(), d.stats().creation_txg)
    }
    key(a).cmp(&key(b))
}

fn row(resource: &Resource, exact: bool) -> [String; 5] {
    let props = resource.props();
    let size = |prop| match props.number(prop) {
        Some(n) if exact => n.to_string(),
        Some(n) => nicenum(n, true),
        None => "-".to_owned(),
    };
    let mountpoint = props.string(ZfsProp::Mountpoint).unwrap_or("-");
    [
        resource.name().to_owned(),
        size(ZfsProp::Used),
        size(ZfsProp::Available),
        size(ZfsProp::Referenced),
        mountpoint.to_owned(),
    ]
}

fn print(rows: &[[String; 5]], scripted: bool) {
    if scripted {
        for row in rows {
            println!("{}", row.join("\t"));
        }
        return;
    }
    let widths: [usize; 5] =
        std::array::from_fn(|i| rows.iter().map(|row| row[i].len()).fold(HEADER[i].len(), usize::max));
    let header = HEADER.map(str::to_owned);
    for row in std::iter::once(&header).chain(rows) {
        let [name, used, avail, refer, mountpoint] = row;
        println!(
            "{name:<0$}  {used:>1$}  {avail:>2$}  {refer:>3$}  {mountpoint}",
            widths[0], widths[1], widths[2], widths[3]
        );
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let options = options()?;
    let zfs = Zfs::open()?;
    let roots = if options.roots.is_empty() {
        zfs.pool_names()?
    } else {
        options.roots
    };
    let mut resources = Vec::new();
    for root in &roots {
        let args = WalkResourcesArgs {
            root,
            props: COLUMNS,
            snapshots: options.snapshots,
            ..WalkResourcesArgs::default()
        };
        for resource in zfs.walk_resources(&args)? {
            resources.push(resource?);
        }
    }
    resources.sort_by(order);
    let rows: Vec<[String; 5]> = resources.iter().map(|d| row(d, options.exact)).collect();
    print(&rows, options.scripted);
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("zls: {e}");
            ExitCode::FAILURE
        }
    }
}
