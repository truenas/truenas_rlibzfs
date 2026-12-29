// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::fs::File;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::process::Command;

use common::{CliPool, Loop, ScratchPool, as_root, live, run};
use truenas_rlibzfs::{Errno, PoolState, VdevLabel, clear_vdev_label, read_vdev_label};

const O_EXCL: i32 = 0o200;
const O_DIRECT: i32 = 0o40000;

fn unquoted(text: &str) -> String {
    text.trim_matches('\'').to_owned()
}

fn zdb_labels(file: &str) -> Vec<BTreeMap<String, String>> {
    let out = Command::new("zdb").args(["-l", file]).output().unwrap();
    let out = String::from_utf8(out.stdout).unwrap();
    out.split("LABEL ")
        .skip(1)
        .map(|label| {
            let label = label.split("L2ARC device header").next().unwrap();
            let fields = label.lines().filter_map(|line| line.strip_prefix("    "));
            fields
                .filter(|line| !line.starts_with(' '))
                .filter_map(|line| line.split_once(": ").or_else(|| line.split_once(" = ")))
                .map(|(name, value)| (name.to_owned(), unquoted(value.trim())))
                .collect()
        })
        .collect()
}

fn fields(label: &VdevLabel) -> BTreeMap<String, String> {
    let state = match label.state {
        PoolState::Active => 0,
        PoolState::Exported => 1,
        PoolState::Destroyed => 2,
        PoolState::Spare => 3,
        PoolState::L2cache => 4,
        other => panic!("{other:?}"),
    };
    let copies: Vec<String> = (0..label.copies).map(|copy| copy.to_string()).collect();
    let number = |number: Option<u64>| number.map(|number| number.to_string());
    [
        ("guid", Some(label.guid.to_string())),
        ("state", Some(state.to_string())),
        ("labels", Some(copies.join(" "))),
        ("version", number(label.version)),
        ("name", label.pool.clone()),
        ("pool_guid", number(label.pool_guid)),
        ("txg", number(label.txg)),
        ("hostid", number(label.hostid)),
        ("hostname", label.hostname.clone()),
        ("comment", label.comment.clone()),
        ("compatibility", label.compatibility.clone()),
        ("top_guid", number(label.top_guid)),
        ("vdev_children", number(label.vdev_children)),
        ("ashift", number(label.ashift)),
        ("path", label.path.as_ref().map(|path| path.display().to_string())),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name.to_owned(), value?)))
    .collect()
}

#[test]
fn a_label_reads_here_as_zdb_prints_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let opts = ["-o", "comment=a pool", "-o", "compatibility=openzfs-2.1-linux"];
    let (_pool, files) = CliPool::exported(&live, "labels", &opts, "mirror 0 1 log 2 cache 3 spare 4", 5);
    let ours = |file: &str| read_vdev_label(File::open(file).unwrap()).unwrap();
    for file in &files {
        let label = ours(file).unwrap();
        let mut zdb = zdb_labels(file);
        assert_eq!(zdb.len(), 1, "{file}: {zdb:?}");
        let mut zdb = zdb.remove(0);
        let fields = fields(&label);
        zdb.retain(|name, _| {
            !["errata", "min_alloc", "max_alloc", "create_txg", "is_log", "is_spare"].contains(&name.as_str())
        });
        assert_eq!(fields, zdb, "{file}");
        if let Some(top) = &label.vdev_tree {
            let own = top.iter().find(|vdev| vdev.guid == label.guid).unwrap();
            assert_eq!(own.path.as_deref(), Some(Path::new(file)));
        }
    }
    assert_eq!(ours(&files[0]).unwrap().vdev_tree.unwrap().children.len(), 2);
    run("truncate", &["-s", "0", &files[0]]);
    run("truncate", &["-s", "128M", &files[0]]);
    assert_eq!(ours(&files[0]), None);
}

fn zero_the_rest_of_the_cache_header(device: &str) {
    let device = File::options().read(true).write(true).open(device).unwrap();
    let mut header = [0; 4096];
    device.read_exact_at(&mut header, 4 << 20).unwrap();
    assert_eq!(header[..512], [0; 512]);
    device.write_all_at(&[0; 4096], 4 << 20).unwrap();
}

#[test]
fn a_device_cleared_here_holds_the_bytes_of_its_twin_after_zpool_labelclear() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (pool, files) = ScratchPool::files(&live, "clear", 5, "128M");
    let _guard = CliPool::of_files(
        &live,
        &pool,
        &["-o", "ashift=12"],
        "mirror 0 1 2 cache 3 spare 4",
        &files,
    );
    run("zpool", &["detach", &pool, &files[2]]);
    run("zpool", &["export", &pool]);
    for file in &files {
        let twin = format!("{file}-twin");
        let before = format!("{file}-before");
        for copy in [&twin, &before] {
            run("cp", &["--sparse=always", file, copy]);
        }
        run("zpool", &["labelclear", "-f", &twin]);
        if *file == files[3] {
            zero_the_rest_of_the_cache_header(&twin);
        }
        let device = File::options().read(true).write(true).open(file).unwrap();
        assert_eq!(clear_vdev_label(&device).unwrap(), 4, "{file}");
        run("cmp", &[file, &twin]);
        assert!(
            !Command::new("cmp")
                .args([file, &before])
                .output()
                .unwrap()
                .status
                .success()
        );
        assert_eq!(clear_vdev_label(&device).unwrap(), 0, "{file}");
        assert_eq!(read_vdev_label(&device).unwrap(), None, "{file}");
        run("rm", &[&twin, &before]);
    }
}

#[test]
fn a_detached_device_has_no_label_and_one_of_a_destroyed_pool_says_so() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (pool, files) = ScratchPool::files(&live, "detached", 2, "128M");
    let _guard = CliPool::of_files(&live, &pool, &[], "mirror 0 1", &files);
    run("zpool", &["detach", &pool, &files[1]]);
    assert_eq!(read_vdev_label(File::open(&files[1]).unwrap()).unwrap(), None);
    run("zpool", &["destroy", &pool]);
    let label = read_vdev_label(File::open(&files[0]).unwrap()).unwrap().unwrap();
    assert_eq!((label.state, label.pool), (PoolState::Destroyed, Some(pool)));
}

#[test]
fn a_block_device_is_read_and_cleared_past_the_page_cache_and_not_while_a_pool_uses_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let (pool, files) = ScratchPool::files(&live, "labelled-loops", 2, "128M");
    let loops = [Loop::new(&files[0], "512"), Loop::new(&files[1], "4096")];
    let devices = loops.each_ref().map(|device| device.0.clone());
    let _guard = CliPool::create(&live, &pool, &["-o", "ashift=12"], &[&devices[0], &devices[1]]);
    let open = |device: &str, flags: i32| {
        File::options()
            .read(true)
            .write(true)
            .custom_flags(O_DIRECT | flags)
            .open(device)
    };
    for device in &devices {
        let label = read_vdev_label(open(device, 0).unwrap()).unwrap().unwrap();
        assert_eq!((label.pool.as_deref(), label.copies), (Some(pool.as_str()), 4));
        assert_eq!(open(device, O_EXCL).unwrap_err().raw_os_error(), Some(Errno::EBUSY.0));
    }
    run("zpool", &["export", &pool]);
    for device in &devices {
        assert_eq!(clear_vdev_label(open(device, O_EXCL).unwrap()).unwrap(), 4);
        assert_eq!(read_vdev_label(open(device, 0).unwrap()).unwrap(), None);
    }
}
