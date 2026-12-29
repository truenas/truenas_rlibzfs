// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Names the library `libtruenas_rlibzfs.so.N` in its SONAME, where N is `RLIBZFS_ABI_VERSION`.

const SOURCE: &str = "src/lib.rs";

fn main() {
    println!("cargo::rerun-if-changed={SOURCE}");
    let source = std::fs::read_to_string(SOURCE).expect("the source can be read");
    let version: u32 = source
        .lines()
        .find_map(|line| line.strip_prefix("pub const RLIBZFS_ABI_VERSION: u32 = "))
        .and_then(|version| version.trim_end_matches(';').parse().ok())
        .expect("the source defines RLIBZFS_ABI_VERSION");
    println!("cargo::rustc-cdylib-link-arg=-Wl,-soname,libtruenas_rlibzfs.so.{version}");
}
