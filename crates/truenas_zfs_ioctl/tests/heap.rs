// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::testing::{fake, file_vdev_root, put_nvlist, secret_memory};
use truenas_zfs_ioctl::{
    ChangeKeyArgs, CreateArgs, CreateKind, Ioc, KeyChange, LoadKeyArgs, PoolCreateArgs, WrappingKey,
};

struct Watching;

type Watched = &'static [(&'static str, &'static [u8])];

thread_local! {
    static WATCHED: Cell<Watched> = const { Cell::new(&[]) };
    static SEEN: Cell<Option<(&'static str, usize)>> = const { Cell::new(None) };
}

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        inspect(unsafe { std::slice::from_raw_parts(ptr, layout.size()) });
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Watching = Watching;

fn inspect(block: &[u8]) {
    let _ = WATCHED.try_with(|watched| {
        let found = watched
            .get()
            .iter()
            .find(|(_, bytes)| block.windows(bytes.len()).any(|window| window == *bytes));
        if let Some(&(what, _)) = found {
            let _ = SEEN.try_with(|seen| seen.set(Some((what, block.len()))));
        }
    });
}

fn watch(watched: Watched) {
    SEEN.set(None);
    WATCHED.set(watched);
}

fn seen() -> Option<(&'static str, usize)> {
    WATCHED.set(&[]);
    SEEN.get()
}

static KEY: [u8; 32] = *b"no heap block may hold this key!";

fn packed_pair(name: &str, value: NvValue, end: usize) -> &'static [u8] {
    let mut list = NvList::new();
    list.push(name, value).unwrap();
    let packed = list.pack_native().unwrap();
    Box::leak(Box::from(&packed[16..packed.len() - end]))
}

#[test]
fn no_heap_block_ever_holds_a_key_or_a_packed_list_that_carries_one() {
    if !secret_memory() {
        return;
    }
    let delivered = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&delivered);
    let device = fake(move |ioc, cmd, src, dst| {
        let end = src.len().saturating_sub(8);
        if src.get(end.saturating_sub(KEY.len())..end) == Some(&KEY[..]) {
            count.fetch_add(1, Ordering::Relaxed);
        }
        match ioc {
            Ioc::Create => put_nvlist(cmd, dst, &NvList::new()),
            _ => Ok(()),
        }
    });
    let mut key = WrappingKey::zeroed().unwrap();
    key.as_mut_bytes().copy_from_slice(&KEY);
    let mut props = NvList::new();
    props.push("keyformat", 1u64).unwrap();
    let config = file_vdev_root("/var/tmp/vdev");
    watch(Box::leak(Box::new([
        ("the key", &KEY[..]),
        (
            "a packed hidden_args",
            packed_pair("hidden_args", NvValue::Nvlist(NvList::new()), 32),
        ),
        ("a packed property", packed_pair("keyformat", NvValue::Uint64(1), 4)),
        (
            "a packed vdev",
            packed_pair("path", NvValue::String(c"/var/tmp/vdev".into()), 4),
        ),
    ])));
    device
        .load_key(&LoadKeyArgs {
            name: "tank/a",
            key: &key,
            verify_only: false,
        })
        .unwrap();
    device
        .change_key(&ChangeKeyArgs {
            name: "tank/a",
            change: KeyChange::NewKey {
                props: &props,
                key: &key,
            },
        })
        .unwrap();
    device
        .create(&CreateArgs {
            name: "tank/b",
            kind: CreateKind::Filesystem,
            props: Some(&props),
            key: Some(&key),
        })
        .unwrap();
    device
        .pool_create(&PoolCreateArgs {
            name: "tank",
            config: &config,
            props: Some(&props),
            key: Some(&key),
        })
        .unwrap();
    drop((device, props, config));
    let seen = seen();
    assert_eq!(delivered.load(Ordering::Relaxed), 4);
    assert_eq!(seen, None, "(what a heap block held, its length)");
}
