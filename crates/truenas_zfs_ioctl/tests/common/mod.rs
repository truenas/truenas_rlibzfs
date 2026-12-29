// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(dead_code, unreachable_pub, unused_imports)]

use std::process::Command;

pub use truenas_zfs_ioctl::testing::{as_root, as_user, file_vdev_root, list_of, run, secret_memory, text};
use truenas_zfs_ioctl::{CreateArgs, SnapshotArgs, ZfsDevice};

pub struct Live {
    pub dev: ZfsDevice,
    pub pool: String,
}

pub fn live() -> Option<Live> {
    let Ok(pool) = std::env::var("TRUENAS_RLIBZFS_TEST_POOL") else {
        assert!(
            std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_ZFS").is_none(),
            "TRUENAS_RLIBZFS_REQUIRE_ZFS is set but TRUENAS_RLIBZFS_TEST_POOL does not name a pool"
        );
        eprintln!("skipped: TRUENAS_RLIBZFS_TEST_POOL does not name a pool that tools/fixture.sh built");
        return None;
    };
    Some(Live {
        dev: ZfsDevice::open().unwrap(),
        pool,
    })
}

pub fn filesystem(live: &Live, name: &str) {
    live.dev
        .create(&CreateArgs {
            name,
            ..CreateArgs::default()
        })
        .unwrap();
}

pub fn snapshot(live: &Live, snapshots: &[&str]) {
    live.dev.snapshot(&SnapshotArgs { snapshots, props: None }).unwrap();
}

pub fn get(name: &str, props: &str) -> Vec<String> {
    run("zfs", &["get", "-Hp", "-o", "value", props, name])
        .lines()
        .map(str::to_owned)
        .collect()
}

pub fn exists(name: &str) -> bool {
    Command::new("zfs")
        .args(["list", "-H", "-t", "all", "-o", "name", name])
        .output()
        .unwrap()
        .status
        .success()
}

pub fn holds(snapshot: &str) -> Vec<String> {
    let Ok(out) = Command::new("zfs").args(["holds", "-H", snapshot]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| line.split('\t').nth(1).map(str::to_owned))
        .collect()
}

pub struct Tree(pub String);

impl Tree {
    pub fn new(live: &Live, name: &str) -> Self {
        let tree = Self(format!("{}/ioctl-{name}", live.pool));
        tree.destroy();
        tree
    }

    pub fn at(&self, name: &str) -> String {
        format!("{}{name}", self.0)
    }

    fn destroy(&self) {
        let Ok(out) = Command::new("zfs")
            .args(["list", "-H", "-t", "snapshot", "-o", "name", "-r", &self.0])
            .output()
        else {
            return;
        };
        for snapshot in String::from_utf8_lossy(&out.stdout).lines() {
            for tag in holds(snapshot) {
                let _ = Command::new("zfs").args(["release", &tag, snapshot]).output();
            }
        }
        let _ = Command::new("zfs").args(["destroy", "-R", "-f", &self.0]).output();
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub fn soon(check: impl Fn() -> bool) -> bool {
    (0..100).any(|_| {
        let held = check();
        if !held {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        held
    })
}
