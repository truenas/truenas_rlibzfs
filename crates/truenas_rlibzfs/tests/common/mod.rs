// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(dead_code, unreachable_pub, unused_imports)]

pub mod json;

use std::collections::BTreeMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

use truenas_rlibzfs::{
    CreatePoolArgs, CreateResourceArgs, CreateSnapshotsArgs, DEFAULT_HISTORY_PREFIX, DestroyPoolArgs,
    DestroyResourceArgs, Errno, Error, NewResource, NewSnapshots, Prop, Resource, SendProgress, SendStatus,
    SnapshotTree, Source, Value, Zfs, ZfsProp,
};
use truenas_ros::mount::{LSMT_ROOT, Statmount, StatmountMask, iter_mount};
pub use truenas_zfs_ioctl::testing::{as_root, as_user, run};

pub struct Live {
    pub zfs: Zfs,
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
        zfs: Zfs::open().unwrap(),
        pool,
    })
}

pub fn zfs_load_key(resource: &str, stdin: &[u8]) {
    let mut child = Command::new("zfs")
        .args(["load-key", resource])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
}

pub struct Scratch(pub String);

impl Scratch {
    pub fn create(live: &Live, name: &str, props: &[&str]) -> Self {
        let scratch = Self(format!("{}/{name}", live.pool));
        scratch.destroy();
        create_filesystem(live, &scratch.0, props, true);
        scratch
    }

    pub fn create_by_cli(live: &Live, name: &str, props: &[&str]) -> Self {
        let scratch = Self(format!("{}/{name}", live.pool));
        scratch.destroy();
        let mut args = vec!["create"];
        for prop in props {
            args.extend(["-o", prop]);
        }
        args.push(&scratch.0);
        run("zfs", &args);
        scratch
    }

    pub fn mount_point(&self) -> std::path::PathBuf {
        mountpoint(&self.0)
    }

    pub fn named(name: String) -> Self {
        let scratch = Self(name);
        scratch.destroy();
        scratch
    }

    pub fn destroy(&self) {
        let zfs = Zfs::open().unwrap();
        let args = DestroyResourceArgs {
            resource: &self.0,
            recursive: true,
            clones: true,
            release_holds: true,
            force_unmount: true,
            defer: false,
        };
        for _ in 0..50 {
            match zfs.destroy_resource(&args) {
                Err(Error::NotDestroyed { failures, .. })
                    if failures.iter().any(|failure| failure.errno == Errno::EBUSY) =>
                {
                    sleep(Duration::from_millis(100));
                }
                _ => break,
            }
        }
        settle(&self.0);
    }
}

pub fn create_filesystem(live: &Live, name: &str, props: &[&str], mount: bool) {
    let mut args = CreateResourceArgs::new(name, NewResource::Filesystem);
    args.mount = mount;
    for prop in props {
        let (prop, value) = prop.split_once('=').unwrap();
        match value.parse::<u64>() {
            Ok(number) => args.set(prop, number),
            Err(_) => args.set(prop, value),
        }
        .unwrap();
    }
    live.zfs.create_resource(&args).unwrap();
}

pub fn create_volume(live: &Live, name: &str, size: u64) {
    let args = CreateResourceArgs::new(name, NewResource::Volume { size });
    live.zfs.create_resource(&args).unwrap();
}

pub fn create_snapshots(live: &Live, snapshots: &[&str]) {
    live.zfs
        .create_snapshots(&CreateSnapshotsArgs {
            snapshots: NewSnapshots::Named(snapshots),
            user_props: &[],
        })
        .unwrap();
}

pub fn create_snapshot_tree(live: &Live, resource: &str, name: &str, user_props: &[(&str, &str)]) {
    live.zfs
        .create_snapshots(&CreateSnapshotsArgs {
            snapshots: NewSnapshots::Tree(SnapshotTree {
                resource,
                name,
                exclude: &[],
            }),
            user_props,
        })
        .unwrap();
}

pub struct ScratchPool(pub String);

impl ScratchPool {
    pub fn files(live: &Live, name: &str, count: usize, size: &str) -> (String, Vec<String>) {
        let pool = format!("{}-{name}", live.pool);
        Self(pool.clone()).destroy();
        let dir = format!("/var/tmp/{}/{name}", live.pool);
        let _ = std::fs::remove_file(&dir);
        run("mkdir", &["-p", &dir]);
        let files: Vec<String> = (0..count).map(|i| format!("{dir}/d{i}")).collect();
        for file in &files {
            run("rm", &["-f", file]);
            run("truncate", &["-s", size, file]);
        }
        (pool, files)
    }

    pub fn create(live: &Live, args: &mut CreatePoolArgs<'_>) -> Self {
        let root = format!("/var/tmp/{}/root", live.pool);
        args.set("altroot", root.as_str())
            .unwrap()
            .set("cachefile", "none")
            .unwrap();
        live.zfs.create_pool(args).unwrap();
        Self(args.name.to_owned())
    }

    pub fn destroy(&self) {
        let _ = Zfs::open().unwrap().destroy_pool(&DestroyPoolArgs {
            name: &self.0,
            force: true,
        });
    }
}

impl Drop for ScratchPool {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub fn settle(name: &str) {
    let pool = name.split('/').next().unwrap_or(name);
    for args in [&["wait", "-t", "free", pool][..], &["sync", pool]] {
        let _ = Command::new("zpool").args(args).output();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        self.destroy();
    }
}

pub struct Loop(pub String);

impl Loop {
    pub fn new(file: &str, sector: &str) -> Self {
        let args = ["--find", "--show", "--sector-size", sector, file];
        Self(run("losetup", &args).trim().to_owned())
    }
}

impl Drop for Loop {
    fn drop(&mut self) {
        let _ = Command::new("losetup").args(["--detach", &self.0]).output();
    }
}

pub struct ExtraMount(pub String);

impl ExtraMount {
    pub fn new(args: &[&str]) -> Self {
        let dir = Self(run("mktemp", &["-d"]).trim().to_owned());
        run("mount", &[args, &[dir.0.as_str()]].concat());
        dir
    }
}

impl Drop for ExtraMount {
    fn drop(&mut self) {
        let _ = Command::new("umount").arg(&self.0).output();
        let _ = std::fs::remove_dir(&self.0);
    }
}

pub fn mountpoint(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(run("zfs", &["get", "-H", "-o", "value", "mountpoint", name]).trim())
}

pub fn immutable(dir: &str) -> bool {
    std::fs::File::create(format!("{dir}/probe")).is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
}

pub fn fill(fs: &str, name: &str, len: usize, seed: u64) {
    let mut x = seed | 1;
    let data: Vec<u8> = (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()[0]
        })
        .collect();
    std::fs::write(mountpoint(fs).join(name), data).unwrap();
}

pub fn zfs_send(args: &[&str]) -> Vec<u8> {
    let out = Command::new("zfs").arg("send").args(args).output().unwrap();
    assert!(
        out.status.success(),
        "zfs send {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

pub fn receive_by_cli(args: &[&str], stream: &[u8]) -> Result<(), String> {
    let mut child = Command::new("zfs")
        .arg("receive")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let out = std::thread::scope(|scope| {
        scope.spawn(move || {
            let _ = stdin.write_all(stream);
        });
        child.wait_with_output().unwrap()
    });
    match out.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&out.stderr).into_owned()),
    }
}

pub fn resume_token(name: &str) -> String {
    run("zfs", &["get", "-H", "-o", "value", "receive_resume_token", name])
        .trim()
        .to_owned()
}

pub fn polled<T>(zfs: &Zfs, progress: &SendProgress, run: impl FnOnce() -> T) -> (T, Vec<SendStatus>) {
    let seen = std::sync::Mutex::new(Vec::new());
    let done = std::sync::atomic::AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(std::sync::atomic::Ordering::Relaxed) {
                if let Some(status) = progress.status(zfs).unwrap() {
                    seen.lock().unwrap().push(status);
                }
                sleep(Duration::from_millis(1));
            }
        });
        let result = run();
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        result
    });
    (result, seen.into_inner().unwrap())
}

pub fn refused_by(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(!out.status.success(), "{program} {args:?} did not fail");
    String::from_utf8_lossy(&out.stderr).into_owned()
}

pub fn pool_names() -> Vec<String> {
    run("zpool", &["list", "-H", "-o", "name"])
        .lines()
        .map(str::to_owned)
        .collect()
}

pub fn fixture_pools(live: &Live) -> Vec<String> {
    let prefix = format!("{}-", live.pool);
    pool_names()
        .into_iter()
        .filter(|name| *name == live.pool || name.starts_with(&prefix))
        .collect()
}

pub fn tree_names(top: &str) -> Vec<String> {
    let out = Command::new("zfs")
        .args(["list", "-H", "-o", "name", "-t", "all", "-r", top])
        .output()
        .unwrap();
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect()
}

pub fn zfs_mounts(top: &str, mask: StatmountMask) -> Vec<Statmount> {
    let under = |source: &str| {
        source
            .strip_prefix(top)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '@']))
    };
    iter_mount(
        LSMT_ROOT,
        false,
        mask | StatmountMask::FS_TYPE | StatmountMask::SB_SOURCE,
    )
    .unwrap()
    .filter_map(Result::ok)
    .filter(|mount| mount.fs_type.as_deref() == Some("zfs") && mount.sb_source.as_deref().is_some_and(under))
    .collect()
}

pub fn vdev_ashifts(pool: &str) -> Vec<String> {
    run(
        "zpool",
        &["get", "-Hp", "-o", "name,value", "ashift", pool, "all-vdevs"],
    )
    .lines()
    .map(str::to_owned)
    .collect()
}

pub fn settings(pool: &str, side: &str) -> Vec<String> {
    let pool_props = run("zpool", &["get", "-Hp", "-o", "property,value,source", "all", pool]);
    let root_props = run("zfs", &["get", "-Hp", "-o", "property,value,source", "all", pool]);
    let kept = |line: &&str| !line.ends_with("\t-");
    pool_props
        .lines()
        .filter(kept)
        .map(|line| format!("pool {line}"))
        .chain(vdev_ashifts(pool).iter().map(|line| format!("ashift {line}")))
        .chain(root_props.lines().filter(kept).map(|line| format!("root {line}")))
        .map(|line| line.replace(side, "side"))
        .collect()
}

pub fn logged(pool: &str) -> Vec<String> {
    let prefix = format!(" {DEFAULT_HISTORY_PREFIX}");
    run("zpool", &["history", pool])
        .lines()
        .filter_map(|line| line.split_once(&prefix).map(|(_, rest)| rest.to_owned()))
        .collect()
}

pub fn source(source: &Source) -> String {
    match source {
        Source::None => "-".into(),
        Source::Default => "default".into(),
        Source::Temporary => "temporary".into(),
        Source::Local => "local".into(),
        Source::Received => "received".into(),
        Source::Inherited(from) => format!("inherited from {from}"),
    }
}

pub fn pylibzfs(script: &str, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
    let out = Command::new("python3")
        .arg("-c")
        .arg(script)
        .args(args)
        .envs(env.iter().copied())
        .output()
        .unwrap();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_PYLIBZFS").is_none(),
            "TRUENAS_RLIBZFS_REQUIRE_PYLIBZFS is set but truenas_pylibzfs failed: {stderr}"
        );
        eprintln!("skipped: truenas_pylibzfs failed: {stderr}");
        return None;
    }
    Some(String::from_utf8(out.stdout).unwrap())
}

pub type Table = BTreeMap<String, BTreeMap<String, (String, String)>>;

pub fn cli_table(args: &[&str]) -> Table {
    let mut table = Table::new();
    for line in run("zfs", args).lines() {
        let fields: Vec<&str> = line.splitn(4, '\t').collect();
        let [name, prop, value, source] = fields[..] else {
            panic!("{line:?}")
        };
        table
            .entry(name.to_owned())
            .or_default()
            .insert(prop.to_owned(), (value.to_owned(), source.to_owned()));
    }
    table
}

pub fn literal(prop: ZfsProp, p: &Prop) -> String {
    match (&p.value, prop) {
        (Value::Index(n, _), ZfsProp::Mounted) => if *n == 0 { "no" } else { "yes" }.to_owned(),
        (Value::Index(_, Some(name)), _) => (*name).to_owned(),
        (Value::Index(n, None), _) => format!("unnamed {n}"),
        (Value::Number(n), ZfsProp::Compressratio | ZfsProp::Refratio) => {
            format!("{}.{:02}", n / 100, n % 100)
        }
        (
            Value::Number(u64::MAX),
            ZfsProp::FilesystemLimit | ZfsProp::SnapshotLimit | ZfsProp::FilesystemCount | ZfsProp::SnapshotCount,
        ) => "none".to_owned(),
        (Value::Number(n), _) => n.to_string(),
        (Value::String(s), _) => s.clone(),
        (Value::Names(names), _) => names.join(","),
        (Value::Guids(guids), _) if guids.is_empty() => "none".to_owned(),
        (Value::Guids(guids), _) => guids.iter().map(u64::to_string).collect::<Vec<_>>().join(","),
    }
}

pub fn ours(resources: &[Resource], keep: impl Fn(ZfsProp) -> bool, user: bool) -> Table {
    let mut table = Table::new();
    for resource in resources {
        let row = table.entry(resource.name().to_owned()).or_default();
        for (prop, p) in resource.props().iter().filter(|(prop, _)| keep(*prop)) {
            row.insert(prop.name().to_owned(), (literal(prop, p), source(&p.source)));
        }
        if user {
            for (name, p) in resource.props().user() {
                row.insert(name.clone(), (p.value.as_str().unwrap().to_owned(), source(&p.source)));
            }
        }
    }
    table
}

pub fn assert_tables(ours: &Table, cli: &Table) {
    assert_eq!(ours.keys().collect::<Vec<_>>(), cli.keys().collect::<Vec<_>>());
    for (name, row) in cli {
        let mine = &ours[name];
        for (prop, expected) in row {
            assert_eq!(mine.get(prop), Some(expected), "{name} {prop}");
        }
        for prop in mine.keys() {
            assert!(row.contains_key(prop), "{name} {prop} is not in zfs get");
        }
    }
}

pub fn with_files(words: &str, files: &[String]) -> Vec<String> {
    words
        .split_whitespace()
        .map(|word| match word.parse::<usize>() {
            Ok(at) => files[at].clone(),
            Err(_) => word.to_owned(),
        })
        .collect()
}

pub struct CliPool(pub String);

impl CliPool {
    pub fn create(live: &Live, name: &str, opts: &[&str], vdevs: &[&str]) -> Self {
        let root = format!("/var/tmp/{}/root", live.pool);
        let mut args = vec!["create", "-f", "-R", &root];
        args.extend(opts);
        args.push(name);
        args.extend(vdevs);
        run("zpool", &args);
        Self(name.to_owned())
    }

    pub fn of_files(live: &Live, name: &str, opts: &[&str], vdevs: &str, files: &[String]) -> Self {
        let vdevs = with_files(vdevs, files);
        let vdevs: Vec<&str> = vdevs.iter().map(String::as_str).collect();
        Self::create(live, name, opts, &vdevs)
    }

    pub fn exported(live: &Live, name: &str, opts: &[&str], vdevs: &str, count: usize) -> (Self, Vec<String>) {
        let (pool, files) = ScratchPool::files(live, name, count, "128M");
        let guard = Self::of_files(live, &pool, opts, vdevs, &files);
        run("zpool", &["export", &pool]);
        (guard, files)
    }
}

impl Drop for CliPool {
    fn drop(&mut self) {
        let _ = Command::new("zpool").args(["destroy", "-f", &self.0]).output();
    }
}

pub fn vdev_tree(pool: &str, side: &str) -> Vec<String> {
    let status = run("zpool", &["status", "-P", pool]);
    let config = status
        .split_once("config:")
        .and_then(|(_, rest)| rest.split_once("errors:"))
        .map(|(config, _)| config)
        .unwrap();
    config
        .lines()
        .filter(|line| line.starts_with('\t'))
        .skip(1)
        .map(|line| {
            let line = &line[1..];
            let depth = line.len() - line.trim_start().len();
            let words: Vec<&str> = line.split_whitespace().collect();
            format!(
                "{depth} {} {}",
                words[0].replace(side, "side"),
                words.get(1).unwrap_or(&"")
            )
        })
        .collect()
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
