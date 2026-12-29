// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Shows pools as `zpool status` does: `zstatus [-v] [POOL...]`.
//!
//! It explains a status as `zpool status` does, wrapped at 80 columns, and puts a scan on one line. It leaves out
//! checkpoints, removals and RAID-Z expansions. `-v` lists the files with errors, which needs root.

mod common;

use std::error::Error;
use std::path::Path;
use std::process::ExitCode;

use common::nicenum;
use truenas_rlibzfs::{
    Pool, PoolArgs, PoolMask, PoolStatus, PoolsArgs, ScanFunc, ScanState, ScanStats, Vdev, VdevAux, VdevClass,
    VdevNameArgs, VdevState, Zfs,
};

/// The width of the name column (`max_width`, `cmd/zpool/zpool_main.c`).
fn width(vdev: &Vdev, depth: usize, extra: &[&Vdev]) -> usize {
    let own = vdev.name(&VdevNameArgs::default()).len() + depth;
    vdev.children
        .iter()
        .chain(extra.iter().copied())
        .map(|child| width(child, depth + 2, &[]))
        .fold(own, usize::max)
}

fn note(vdev: &Vdev, aux: VdevAux, errors: u64, slow_ios: u64) -> &'static str {
    match aux {
        VdevAux::None => "",
        VdevAux::OpenFailed => "cannot open",
        VdevAux::BadGuidSum => "missing device",
        VdevAux::NoReplicas => "insufficient replicas",
        VdevAux::VersionNewer => "newer version",
        VdevAux::UnsupFeat => "unsupported feature(s)",
        VdevAux::AshiftTooBig => "unsupported minimum blocksize",
        VdevAux::Spared | VdevAux::Active => "currently in use",
        VdevAux::ErrExceeded if errors == 0 && vdev.is_leaf() && slow_ios > 0 => "too many slow I/Os",
        VdevAux::ErrExceeded => "too many errors",
        VdevAux::IoFailure => "experienced I/O failures",
        VdevAux::BadLog => "bad intent log",
        VdevAux::External => "external device fault",
        VdevAux::SplitPool => "split into new pool",
        VdevAux::ChildrenOffline => "all children offline",
        VdevAux::BadLabel => "invalid label",
        _ => "corrupted data",
    }
}

/// Prints a vdev and the vdevs of the normal class beneath it (`print_status_config`, `cmd/zpool/zpool_main.c`).
fn print_vdev(vdev: &Vdev, name: &str, depth: usize, width: usize, spare: bool, scanning: Option<ScanFunc>) {
    if vdev.vdev_type == "indirect" {
        return;
    }
    let Some(stats) = &vdev.stats else { return };
    let mut state = stats.health().to_string();
    if spare && stats.aux == VdevAux::Spared {
        state = "INUSE".to_owned();
    } else if spare && stats.state == VdevState::Healthy {
        state = "AVAIL".to_owned();
    }
    let mut line = format!(
        "\t{:indent$}{name:<pad$}  {state:<8}",
        "",
        indent = depth,
        pad = width - depth
    );
    if !spare {
        let counts = [stats.read_errors, stats.write_errors, stats.checksum_errors];
        for count in counts {
            line += &format!(" {:>5}", nicenum(count, false));
        }
    }
    let errors = stats.read_errors + stats.write_errors + stats.checksum_errors;
    if vdev.not_present {
        let path = vdev.path.as_deref().unwrap_or(Path::new(""));
        line += &format!("  was {}", path.display());
    } else if stats.aux != VdevAux::None {
        line += &format!("  {}", note(vdev, stats.aux, errors, stats.slow_ios));
    } else if vdev.is_leaf() && !spare && stats.configured_ashift < stats.physical_ashift {
        let sizes = (1u64 << stats.configured_ashift, 1u64 << stats.physical_ashift);
        line += &format!("  block size: {}B configured, {}B native", sizes.0, sizes.1);
    }
    if stats.scan_removing {
        line += "  (removing)";
    } else if stats.noalloc {
        line += "  (non-allocating)";
    }
    if let Some(func) = scanning
        && vdev.is_leaf()
        && stats.state == VdevState::Healthy
    {
        if stats.scan_processed != 0 {
            line += if func == ScanFunc::Resilver {
                "  (resilvering)"
            } else {
                "  (repairing)"
            };
        } else if stats.resilver_deferred {
            line += "  (awaiting resilver)";
        }
    }
    println!("{line}");
    for child in &vdev.children {
        if !child.is_log && !child.is_hole && child.alloc_bias.is_none() {
            print_vdev(
                child,
                &child.name(&VdevNameArgs::default()),
                depth + 2,
                width,
                spare,
                scanning,
            );
        }
    }
}

fn scan(stats: &ScanStats) -> Option<String> {
    let what = match stats.func {
        ScanFunc::Scrub => "scrub",
        ScanFunc::Resilver => "resilver",
        ScanFunc::ErrorScrub => "error scrub",
        _ => return None,
    };
    Some(match stats.state {
        ScanState::Scanning => format!(
            "{what} in progress, {} of {} issued, {:.2}% done",
            nicenum(stats.issued, true),
            nicenum(stats.to_examine, true),
            stats.percent_done().unwrap_or(0.0)
        ),
        ScanState::Finished => format!("{what} finished with {} errors", stats.errors),
        ScanState::Canceled => format!("{what} canceled"),
        _ => return None,
    })
}

fn paragraph(label: &str, text: &str) {
    let (mut line, mut width) = (label.to_owned(), label.len());
    let mut empty = true;
    for word in text.split(' ') {
        if !empty && width + 1 + word.len() > 80 {
            println!("{line}");
            (line, width, empty) = ("\t".to_owned(), 8, true);
        }
        if !empty {
            line.push(' ');
            width += 1;
        }
        line.push_str(word);
        width += word.len();
        empty = false;
    }
    println!("{line}");
}

fn show(zfs: &Zfs, pool: &Pool, verbose: bool) {
    println!("  pool: {}", pool.name());
    println!(" state: {}", pool.health().map_or("-".to_owned(), |h| h.to_string()));
    if let Some(explanation) = pool.status_explanation() {
        paragraph("status: ", &explanation.reason);
        if let Some(action) = &explanation.action {
            paragraph("action: ", action);
        }
        if let Some(url) = &explanation.url {
            println!("   see: {url}");
        }
    } else if let Some(&status) = pool.status()
        && status != PoolStatus::Ok
    {
        println!("status: {status:?}");
    }
    let Some(config) = pool.config() else {
        println!("config: The configuration cannot be determined.");
        return;
    };
    let scanning = config
        .scan
        .as_ref()
        .filter(|s| s.state == ScanState::Scanning)
        .map(|s| s.func);
    if let Some(line) = config.scan.as_ref().and_then(scan) {
        println!("  scan: {line}");
    }
    let root = &config.vdev_tree;
    let extra: Vec<&Vdev> = config.spares.iter().chain(&config.l2cache).collect();
    let width = width(root, 0, &extra).max(10);
    println!("config:\n");
    println!(
        "\t{:<width$}  {:<8} {:>5} {:>5} {:>5}",
        "NAME", "STATE", "READ", "WRITE", "CKSUM"
    );
    print_vdev(root, pool.name(), 0, width, false, scanning);
    let classes = [
        ("dedup\t", VdevClass::Dedup),
        ("special\t", VdevClass::Special),
        ("logs\t", VdevClass::Log),
        ("cache", VdevClass::Cache),
        ("spares", VdevClass::Spare),
    ];
    for (title, class) in classes {
        let members: Vec<&Vdev> = config.vdevs(class).collect();
        if !members.is_empty() {
            println!("\t{title}");
        }
        for vdev in members {
            let name = vdev.name(&VdevNameArgs::default());
            print_vdev(vdev, &name, 2, width, class == VdevClass::Spare, scanning);
        }
    }
    let Some(count) = config.error_count else { return };
    println!();
    if count == 0 {
        println!("errors: No known data errors");
    } else if !verbose {
        println!("errors: {count} data errors, use '-v' for a list");
    } else {
        match zfs.error_log(pool.name()) {
            Err(e) => println!("errors: List of errors unavailable: {e}"),
            Ok(entries) => {
                println!("errors: Permanent errors have been detected in the following files:\n");
                for entry in entries {
                    match zfs.error_entry_path(pool.name(), entry) {
                        Ok(path) => println!("{:7} {}", "", path.display()),
                        Err(e) => println!("{:7} {entry:?}: {e}", ""),
                    }
                }
            }
        }
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut verbose = false;
    let mut names = Vec::new();
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "-v" => verbose = true,
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag}").into()),
            _ => names.push(arg),
        }
    }
    let zfs = Zfs::open()?;
    let want = PoolMask::CONFIG | PoolMask::STATUS;
    let pools: Vec<Pool> = if names.is_empty() {
        zfs.pools(&PoolsArgs {
            want,
            ..PoolsArgs::default()
        })?
        .collect::<Result<_, _>>()?
    } else {
        names
            .iter()
            .map(|name| {
                zfs.pool(&PoolArgs {
                    name,
                    want,
                    ..PoolArgs::default()
                })
            })
            .collect::<Result<_, _>>()?
    };
    for (i, pool) in pools.iter().enumerate() {
        if i > 0 {
            println!();
        }
        show(&zfs, pool, verbose);
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("zstatus: {e}");
            ExitCode::FAILURE
        }
    }
}
