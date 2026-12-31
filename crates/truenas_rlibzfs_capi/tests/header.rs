// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! Has cbindgen make each header of `include/truenas_rlibzfs` from the modules that have its items.

#![allow(missing_docs)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

/// The headers, each with the modules of `src` whose items it declares and the headers that it includes.
const HEADERS: [(&str, &[&str], &[&str]); 10] = [
    ("base", &["lib", "block", "give", "handle", "tables"], &[]),
    ("error", &["error", "call"], &["base"]),
    ("props", &["props"], &["base"]),
    ("key", &["key"], &["base"]),
    (
        "resource",
        &["resource", "change", "mount", "userspace"],
        &["base", "key", "props"],
    ),
    ("snapshot", &["snapshot"], &["base", "props", "resource"]),
    ("vdev", &["vdev"], &["base", "props"]),
    ("pool", &["pool"], &["base", "key", "props", "vdev"]),
    ("events", &["events"], &["base", "vdev"]),
    ("replication", &["replication"], &["base", "error", "key", "props"]),
];

/// How the items that C sees start in Rust, and what a type has in front of its name in C.
const ITEMS: [(&str, Option<&str>); 5] = [
    ("pub struct ", Some("struct")),
    ("pub enum ", Some("enum")),
    ("pub const ", None),
    ("pub extern \"C\" fn ", None),
    ("pub unsafe extern \"C\" fn ", None),
];

struct Item {
    name: String,
    tag: Option<&'static str>,
    header: &'static str,
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    let below = |path: PathBuf| if path.is_dir() { files(&path) } else { vec![path] };
    paths.into_iter().flat_map(below).collect()
}

fn items(src: &Path) -> Vec<Item> {
    let mut items = Vec::new();
    for path in files(src) {
        let module = path.strip_prefix(src).unwrap().iter().next().unwrap().to_str().unwrap();
        let module = module.trim_end_matches(".rs");
        for line in fs::read_to_string(&path).unwrap().lines() {
            let found = ITEMS
                .iter()
                .find_map(|(start, tag)| Some((line.strip_prefix(start)?, *tag)));
            let Some((rest, tag)) = found else { continue };
            let name = rest
                .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap();
            let home = HEADERS.iter().find(|(_, modules, _)| modules.contains(&module));
            let (header, ..) = home.unwrap_or_else(|| panic!("{name} of {} is in no header", path.display()));
            items.push(Item {
                name: name.to_owned(),
                tag,
                header,
            });
        }
    }
    items
}

/// What cbindgen makes of the items of a header. It knows those of the others only by their names.
fn make(header: &str, includes: &[&str], items: &[Item]) -> String {
    let dir = env!("CARGO_MANIFEST_DIR");
    let (own, others): (Vec<_>, Vec<_>) = items.iter().partition(|item| item.header == header);
    let names = |items: &[&Item]| items.iter().map(|item| item.name.clone()).collect::<Vec<_>>();
    let tagged = |item: &&Item| Some(format!("{0} = \"{1} {0}\"\n", item.name, item.tag?));
    let config = format!(
        "include_guard = \"TRUENAS_RLIBZFS_{}_H\"\nincludes = {:?}\n{}\n\
         [export]\ninclude = {:?}\nexclude = {:?}\n[export.rename]\n{}",
        header.to_uppercase(),
        includes.iter().map(|name| format!("{name}.h")).collect::<Vec<_>>(),
        fs::read_to_string(format!("{dir}/cbindgen.toml")).unwrap(),
        names(&own),
        names(&others),
        others.iter().filter_map(tagged).collect::<String>(),
    );
    let path = format!("{}/{header}.toml", env!("CARGO_TARGET_TMPDIR"));
    fs::write(&path, config).unwrap();
    let made = Command::new("cbindgen")
        .args(["--quiet", "--config", &path])
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    String::from_utf8(made.stdout).unwrap()
}

#[test]
fn the_headers_are_what_cbindgen_makes_of_the_source() {
    if let Err(e) = Command::new("cbindgen").arg("--version").output() {
        assert!(
            env::var_os("TRUENAS_RLIBZFS_REQUIRE_CBINDGEN").is_none(),
            "TRUENAS_RLIBZFS_REQUIRE_CBINDGEN is set but cbindgen cannot run: {e}"
        );
        eprintln!("skipped: cbindgen cannot run: {e}");
        return;
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let items = items(&dir.join("src"));
    for (header, _, includes) in HEADERS {
        let made = make(header, includes, &items);
        let path = dir.join(format!("include/truenas_rlibzfs/{header}.h"));
        if env::var_os("TRUENAS_RLIBZFS_WRITE_HEADERS").is_some() {
            fs::write(&path, &made).unwrap();
        }
        assert!(
            fs::read_to_string(&path).is_ok_and(|header| header == made),
            "{} is old, and cbindgen.toml says how to write it again",
            path.display()
        );
    }
}
