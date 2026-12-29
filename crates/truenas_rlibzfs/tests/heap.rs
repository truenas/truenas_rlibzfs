// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Once};

use truenas_nvpair::{NvList, NvValue};
use truenas_rlibzfs::{
    ChangeEncryptionKeyArgs, KeyFormat, KeySource, LoadEncryptionKeyArgs, NewKeySource, OpenArgs, Secret, Zfs,
};
use truenas_zfs_ioctl::Ioc;
use truenas_zfs_ioctl::testing::{fake, name, put_nvlist, secret_memory};

struct Watching;

type Watched = &'static [(&'static str, &'static [u8])];

thread_local! {
    static WATCHED: Cell<Watched> = const { Cell::new(&[]) };
    static SEEN: Cell<Option<(&'static str, usize)>> = const { Cell::new(None) };
    static OPENSSL_ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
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

#[allow(unsafe_code)]
mod openssl {
    use super::*;

    type Malloc = unsafe extern "C" fn(usize, *const c_char, c_int) -> *mut c_void;
    type Realloc = unsafe extern "C" fn(*mut c_void, usize, *const c_char, c_int) -> *mut c_void;
    type Free = unsafe extern "C" fn(*mut c_void, *const c_char, c_int);

    unsafe extern "C" {
        fn CRYPTO_set_mem_functions(malloc: Malloc, realloc: Realloc, free: Free) -> c_int;
        fn malloc(size: usize) -> *mut c_void;
        fn realloc(ptr: *mut c_void, size: usize) -> *mut c_void;
        fn free(ptr: *mut c_void);
    }

    unsafe extern "C" fn counted_malloc(size: usize, _: *const c_char, _: c_int) -> *mut c_void {
        count();
        unsafe { malloc(size) }
    }

    unsafe extern "C" fn counted_realloc(ptr: *mut c_void, size: usize, _: *const c_char, _: c_int) -> *mut c_void {
        count();
        unsafe { realloc(ptr, size) }
    }

    unsafe extern "C" fn uncounted_free(ptr: *mut c_void, _: *const c_char, _: c_int) {
        unsafe { free(ptr) }
    }

    fn count() {
        let _ = OPENSSL_ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
    }

    pub(super) fn count_allocations() {
        static SET: Once = Once::new();
        SET.call_once(|| {
            let set = unsafe { CRYPTO_set_mem_functions(counted_malloc, counted_realloc, uncounted_free) };
            assert_eq!(set, 1, "OpenSSL allocated before its allocator was set");
        });
    }
}

fn openssl_allocations() -> usize {
    OPENSSL_ALLOCATIONS.get()
}

const fn key(start: u8) -> [u8; 32] {
    let mut key = [0; 32];
    let mut i = 0;
    while i < key.len() {
        key[i] = start.wrapping_add((i as u8).wrapping_mul(7));
        i += 1;
    }
    key
}

static RAW: [u8; 32] = key(0x91);
static HEX_KEY: [u8; 32] = key(0x37);
static PASSPHRASE: &[u8] = b"correct horse battery staple";
const SALT: u64 = 0x0102_0304_0506_0708;
const DERIVED: &str = "458ac83acd22afcbcdd86bc9f1becb88d2bd001e2066b5147e5c2aa288728b10";

const RAW_FORMAT: u64 = 1;
const HEX_FORMAT: u64 = 2;
const PASSPHRASE_FORMAT: u64 = 3;
const AES_256_GCM: u64 = 8;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn leak(bytes: Vec<u8>) -> &'static [u8] {
    Box::leak(bytes.into_boxed_slice())
}

fn packed_pair(name: &str, value: NvValue, end: usize) -> &'static [u8] {
    let mut list = NvList::new();
    list.push(name, value).unwrap();
    let packed = list.pack_native().unwrap();
    leak(packed[16..packed.len() - end].to_vec())
}

fn encrypted(root: &str, format: u64, location: &str) -> NvList {
    let mut list = NvList::new();
    for (prop, number) in [
        ("encryption", AES_256_GCM),
        ("keyformat", format),
        ("pbkdf2salt", SALT),
        ("pbkdf2iters", 1000),
    ] {
        let mut entry = NvList::new();
        entry.push("value", number).unwrap();
        list.push(prop, NvValue::Nvlist(entry)).unwrap();
    }
    for (prop, text) in [("encryptionroot", root), ("keylocation", location)] {
        let mut entry = NvList::new();
        entry.push_string("value", text).unwrap();
        entry.push_string("source", root).unwrap();
        list.push(prop, NvValue::Nvlist(entry)).unwrap();
    }
    list
}

struct KeyFile(PathBuf);

impl Drop for KeyFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn openssl_allocates_nothing_while_a_key_is_derived_from_a_passphrase_so_none_of_it_reaches_its_heap() {
    openssl::count_allocations();
    if !secret_memory() {
        return;
    }
    let device = fake(|ioc, cmd, _, dst| match ioc {
        Ioc::ObjsetStats => {
            cmd.zc_objset_stats.dds_type = 2;
            put_nvlist(cmd, dst, &encrypted("tank/pass", PASSPHRASE_FORMAT, "prompt"))
        }
        Ioc::PoolGetProps => put_nvlist(cmd, dst, &NvList::new()),
        _ => Ok(()),
    });
    let zfs = Zfs::from_device(device, &OpenArgs { history_prefix: None }).unwrap();
    let passphrase = Secret::new(PASSPHRASE).unwrap();
    let before = openssl_allocations();
    zfs.load_encryption_key(&LoadEncryptionKeyArgs {
        resource: "tank/pass",
        key: KeySource::Key(&passphrase),
    })
    .unwrap();
    assert_eq!(openssl_allocations() - before, 0);
}

#[test]
fn no_heap_block_rust_allocates_ever_holds_key_material_a_wrapping_key_or_a_list_that_carries_one() {
    openssl::count_allocations();
    if !secret_memory() {
        return;
    }
    let derived = leak(
        (0..DERIVED.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&DERIVED[i..i + 2], 16).unwrap())
            .collect(),
    );
    let hex_text = leak(hex(&HEX_KEY).into_bytes());
    let file = KeyFile(std::env::temp_dir().join(format!("truenas_rlibzfs-heap-{}", std::process::id())));
    std::fs::write(&file.0, [hex_text, b"\n"].concat()).unwrap();
    let location = format!("file://{}", file.0.display());
    let resources = [
        ("tank/pass", encrypted("tank/pass", PASSPHRASE_FORMAT, "prompt")),
        ("tank/hex", encrypted("tank/hex", HEX_FORMAT, &location)),
        ("tank/raw", encrypted("tank/raw", RAW_FORMAT, "prompt")),
    ];
    let delivered = Arc::new(AtomicUsize::new(0));
    let changed = Arc::new(AtomicUsize::new(0));
    let (keys, changes) = (Arc::clone(&delivered), Arc::clone(&changed));
    let device = fake(move |ioc, cmd, src, dst| match ioc {
        Ioc::ObjsetStats => {
            cmd.zc_objset_stats.dds_type = 2;
            let resource = name(cmd);
            let (_, props) = resources.iter().find(|(name, _)| *name == resource).unwrap();
            put_nvlist(cmd, dst, props)
        }
        Ioc::PoolGetProps => put_nvlist(cmd, dst, &NvList::new()),
        Ioc::LoadKey | Ioc::ChangeKey => {
            let end = src.len() - 8;
            let sent = &src[end - 32..end];
            if [&RAW[..], &HEX_KEY[..], derived].contains(&sent) {
                keys.fetch_add(1, Ordering::Relaxed);
            }
            if ioc == Ioc::ChangeKey {
                changes.fetch_add(1, Ordering::Relaxed);
            }
            Ok(())
        }
        _ => Ok(()),
    });
    let zfs = Zfs::from_device(device, &OpenArgs { history_prefix: None }).unwrap();
    let raw = Secret::new(&RAW).unwrap();
    let passphrase = Secret::new(PASSPHRASE).unwrap();
    watch(Box::leak(Box::new([
        ("the raw key", &RAW[..]),
        ("the hex key", hex_text),
        ("the decoded hex key", &HEX_KEY[..]),
        ("the passphrase", PASSPHRASE),
        ("the key derived from the passphrase", derived),
        (
            "a packed hidden_args",
            packed_pair("hidden_args", NvValue::Nvlist(NvList::new()), 32),
        ),
    ])));
    let load = |resource, key| {
        zfs.load_encryption_key(&LoadEncryptionKeyArgs { resource, key })
            .unwrap()
    };
    load("tank/pass", KeySource::Key(&passphrase));
    load("tank/hex", KeySource::KeyLocationProperty);
    load("tank/raw", KeySource::Key(&raw));
    let change = |resource, format, key| {
        zfs.change_encryption_key(&ChangeEncryptionKeyArgs::new(resource, format, key))
            .unwrap();
    };
    change("tank/raw", KeyFormat::Hex, NewKeySource::Location(&location));
    change("tank/hex", KeyFormat::Raw, NewKeySource::Key(&raw));
    change("tank/pass", KeyFormat::Passphrase, NewKeySource::Key(&passphrase));
    drop(zfs);
    let seen = seen();
    assert_eq!(delivered.load(Ordering::Relaxed), 5);
    assert_eq!(changed.load(Ordering::Relaxed), 3);
    assert_eq!(seen, None, "(what a heap block held, its length)");
}
