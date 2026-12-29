// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::Errno;
use truenas_zfs_ioctl::testing::{name, put_nvlist};

use super::*;

#[derive(Default)]
struct Counts {
    generation: AtomicU64,
    checks: AtomicUsize,
    reads: AtomicUsize,
}

impl Counts {
    fn get(&self) -> (usize, usize) {
        (self.checks.load(Ordering::Relaxed), self.reads.load(Ordering::Relaxed))
    }
}

fn kernel(counts: Arc<Counts>) -> Zfs {
    counts.generation.store(1, Ordering::Relaxed);
    Zfs::fake(move |ioc, cmd, _, dst| match ioc {
        Ioc::PoolConfigs => {
            counts.checks.fetch_add(1, Ordering::Relaxed);
            let now = counts.generation.load(Ordering::Relaxed);
            if cmd.zc_cookie == now {
                return Err(Errno::EEXIST);
            }
            cmd.zc_cookie = now;
            put_nvlist(cmd, dst, &NvList::new())
        }
        Ioc::PoolGetProps => {
            counts.reads.fetch_add(1, Ordering::Relaxed);
            let mut altroot = NvList::new();
            altroot.push_string("value", "/mnt").unwrap();
            let mut props = NvList::new();
            props.push("altroot", altroot).unwrap();
            put_nvlist(cmd, dst, &props)
        }
        _ => panic!("unexpected {ioc}"),
    })
}

#[test]
fn a_cached_altroot_is_read_again_only_once_the_pool_generation_moves() {
    let counts = Arc::new(Counts::default());
    let zfs = kernel(counts.clone());
    let root = Some("/mnt".to_owned());
    assert_eq!(zfs.altroot("tank", Altroot::Cached).unwrap(), root);
    assert_eq!(counts.get(), (1, 1));
    assert_eq!(zfs.altroot("tank", Altroot::Cached).unwrap(), root);
    assert_eq!(counts.get(), (2, 1));
    assert_eq!(zfs.altroot("other", Altroot::Cached).unwrap(), root);
    assert_eq!(counts.get(), (3, 2));
    counts.generation.store(2, Ordering::Relaxed);
    assert_eq!(zfs.altroot("tank", Altroot::Cached).unwrap(), root);
    assert_eq!(counts.get(), (4, 3));
}

#[test]
fn a_fresh_or_known_altroot_neither_uses_nor_fills_the_cache() {
    let counts = Arc::new(Counts::default());
    let zfs = kernel(counts.clone());
    let root = Some("/mnt".to_owned());
    assert_eq!(zfs.altroot("other", Altroot::Cached).unwrap(), root);
    assert_eq!(counts.get(), (1, 1));
    assert_eq!(
        zfs.altroot("tank", Altroot::Known(Some("/x"))).unwrap(),
        Some("/x".to_owned())
    );
    assert_eq!(zfs.altroot("other", Altroot::Known(None)).unwrap(), None);
    assert_eq!(counts.get(), (1, 1));
    assert_eq!(zfs.altroot("tank", Altroot::Fresh).unwrap(), root);
    assert_eq!(counts.get(), (1, 2));
    assert_eq!(zfs.altroot("tank", Altroot::Cached).unwrap(), root);
    assert_eq!(counts.get(), (2, 3));
    assert_eq!(zfs.altroot("tank", Altroot::Fresh).unwrap(), root);
    assert_eq!(counts.get(), (2, 4));
}

struct Slow {
    zfs: Zfs,
    generation: Arc<AtomicU64>,
    entered: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
}

fn slow_to_read_the_altroot_of_slow() -> Slow {
    let (enter, entered) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let generation = Arc::new(AtomicU64::new(1));
    let now = Arc::clone(&generation);
    let zfs = Zfs::fake(move |ioc, cmd, _, dst| match ioc {
        Ioc::PoolConfigs => {
            let now = now.load(Ordering::Relaxed);
            if cmd.zc_cookie == now {
                return Err(Errno::EEXIST);
            }
            cmd.zc_cookie = now;
            put_nvlist(cmd, dst, &NvList::new())
        }
        Ioc::PoolGetProps => {
            let pool = name(cmd);
            if pool == "slow" {
                enter.send(()).unwrap();
                released
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10))
                    .map_err(|_| Errno::EIO)?;
            }
            let mut altroot = NvList::new();
            altroot.push_string("value", &format!("/{pool}")).unwrap();
            let mut props = NvList::new();
            props.push("altroot", altroot).unwrap();
            put_nvlist(cmd, dst, &props)
        }
        _ => panic!("unexpected {ioc}"),
    });
    Slow {
        zfs,
        generation,
        entered,
        release,
    }
}

#[test]
fn a_lookup_waits_for_no_other_thread_s_ioctls_and_one_read_across_a_generation_move_is_not_kept() {
    let slow = slow_to_read_the_altroot_of_slow();
    let zfs = &slow.zfs;
    thread::scope(|scope| {
        let reader = scope.spawn(|| zfs.altroot("slow", Altroot::Cached));
        slow.entered.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(
            zfs.altroot("quick", Altroot::Cached).unwrap(),
            Some("/quick".to_owned())
        );
        slow.generation.store(2, Ordering::Relaxed);
        assert_eq!(
            zfs.altroot("quick", Altroot::Cached).unwrap(),
            Some("/quick".to_owned())
        );
        slow.release.send(()).unwrap();
        assert_eq!(reader.join().unwrap().unwrap(), Some("/slow".to_owned()));
    });
    assert!(!zfs.altroots().roots.contains_key("slow"));
    assert!(zfs.altroots().roots.contains_key("quick"));
}

#[test]
fn an_altroot_read_while_the_handle_imports_a_pool_is_not_kept_and_those_of_other_pools_are() {
    let slow = slow_to_read_the_altroot_of_slow();
    let zfs = &slow.zfs;
    zfs.altroot("quick", Altroot::Cached).unwrap();
    thread::scope(|scope| {
        let reader = scope.spawn(|| zfs.altroot("slow", Altroot::Cached));
        slow.entered.recv_timeout(Duration::from_secs(10)).unwrap();
        zfs.forget_altroot("slow");
        slow.release.send(()).unwrap();
        assert_eq!(reader.join().unwrap().unwrap(), Some("/slow".to_owned()));
    });
    assert!(!zfs.altroots().roots.contains_key("slow"));
    assert!(zfs.altroots().roots.contains_key("quick"));
}
