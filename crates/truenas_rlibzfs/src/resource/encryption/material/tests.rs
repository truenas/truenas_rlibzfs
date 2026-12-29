// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use openssl::hash::MessageDigest;
use openssl::pkcs5::pbkdf2_hmac;
use truenas_zfs_ioctl::testing::{in_secret_memory, secret_memory};

use super::*;

pub(crate) const PASSPHRASE: &[u8] = b"correct horse battery staple";
pub(crate) const SALT: u64 = 0x0102_0304_0506_0708;
pub(crate) const DERIVED: &str = "458ac83acd22afcbcdd86bc9f1becb88d2bd001e2066b5147e5c2aa288728b10";

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn reason<T: std::fmt::Debug>(result: Result<T, Error>) -> KeyRefusal {
    match result {
        Err(Error::KeyRefused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

pub(crate) struct KeyFile(PathBuf);

impl KeyFile {
    pub(crate) fn new(name: &str, contents: &[u8]) -> Self {
        let path = std::env::temp_dir().join(format!("truenas_rlibzfs-{}-{name}", std::process::id()));
        std::fs::write(&path, contents).unwrap();
        Self(path)
    }

    pub(crate) fn location(&self) -> String {
        format!("file://{}", self.0.display())
    }
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn passphrase(material: &[u8], iterations: u64, new: bool) -> Result<WrappingKey, Error> {
    derive("tank/enc", KeyFormat::Passphrase, material, SALT, iterations, new)
}

#[test]
fn a_passphrase_is_derived_with_pbkdf2_hmac_sha1_and_the_salt_in_little_endian_order() {
    if !secret_memory() {
        return;
    }
    assert_eq!(hex(passphrase(PASSPHRASE, 1000, false).unwrap().as_bytes()), DERIVED);
}

#[test]
fn pbkdf2_derives_the_key_openssl_derives_for_every_passphrase_length_up_to_512_bytes() {
    if !secret_memory() {
        return;
    }
    let mut state = super::secret_memory(pbkdf2::STATE_LEN).unwrap();
    let material: Vec<u8> = (0..MAX_PASSPHRASE_LEN).map(|i| (i * 37 % 255 + 1) as u8).collect();
    let cases: [(&[u8], u32, usize); 3] = [
        (&SALT.to_le_bytes(), 1, 32),
        (b"salt", 2, 20),
        (b"a longer salt", 3, 41),
    ];
    for len in 1..=MAX_PASSPHRASE_LEN {
        for (salt, iterations, key_len) in cases {
            let (mut ours, mut theirs) = (vec![0; key_len], vec![0; key_len]);
            pbkdf2::hmac_sha1(&mut state, &material[..len], salt, iterations, &mut ours).unwrap();
            pbkdf2_hmac(
                &material[..len],
                salt,
                iterations as usize,
                MessageDigest::sha1(),
                &mut theirs,
            )
            .unwrap();
            assert_eq!(
                ours, theirs,
                "a {len}-byte passphrase, {iterations} iterations, a {key_len}-byte key"
            );
        }
    }
}

#[test]
fn pbkdf2_iterations_are_cut_to_the_c_int_libzfs_passes_and_refused_below_one() {
    if !secret_memory() {
        return;
    }
    let three = passphrase(PASSPHRASE, 3, false).unwrap();
    let cut = passphrase(PASSPHRASE, (1 << 32) + 3, false).unwrap();
    assert_eq!(cut.as_bytes(), three.as_bytes());
    for iterations in [0, 1 << 31, 1 << 32, u64::MAX] {
        assert_eq!(
            reason(passphrase(PASSPHRASE, iterations, false)),
            KeyRefusal::UnusableIterations(iterations)
        );
    }
}

#[test]
fn a_passphrase_with_a_nul_byte_is_refused_new_or_loaded_rather_than_cut_short_there() {
    let materials: [&[u8]; 3] = [
        b"\0correct horse battery staple",
        b"correct horse\0battery staple",
        b"correct horse battery staple\0",
    ];
    for material in materials {
        for new in [true, false] {
            assert_eq!(
                reason(passphrase(material, 1000, new).map(drop)),
                KeyRefusal::NulInPassphrase,
                "{material:?}, new: {new}"
            );
        }
    }
}

#[test]
fn a_hex_key_is_decoded_in_either_case_and_a_raw_key_is_taken_as_it_is() {
    if !secret_memory() {
        return;
    }
    let raw: Vec<u8> = (0..32u8).map(|i| i.wrapping_mul(37).wrapping_add(200)).collect();
    for digits in [hex(&raw), hex(&raw).to_uppercase()] {
        let key = derive("tank/enc", KeyFormat::Hex, digits.as_bytes(), 0, 0, true).unwrap();
        assert_eq!(key.as_bytes(), &raw[..], "{digits}");
    }
    let key = derive("tank/enc", KeyFormat::Raw, &raw, 0, 0, true).unwrap();
    assert_eq!(key.as_bytes(), &raw[..]);
}

#[test]
fn material_of_the_wrong_length_is_refused_and_a_passphrase_only_when_it_is_new() {
    if !secret_memory() {
        return;
    }
    let digits = "0g".repeat(32);
    let cases: [(KeyFormat, &[u8], bool, Option<KeyRefusal>); 11] = [
        (KeyFormat::Raw, &[1; 31], false, Some(KeyRefusal::RawKeyLength)),
        (KeyFormat::Raw, &[1; 33], false, Some(KeyRefusal::RawKeyLength)),
        (KeyFormat::Hex, &[b'a'; 63], false, Some(KeyRefusal::BadHexKey)),
        (KeyFormat::Hex, &[b'a'; 65], false, Some(KeyRefusal::BadHexKey)),
        (KeyFormat::Hex, digits.as_bytes(), false, Some(KeyRefusal::BadHexKey)),
        (
            KeyFormat::Passphrase,
            b"seven77",
            true,
            Some(KeyRefusal::PassphraseLength),
        ),
        (
            KeyFormat::Passphrase,
            &[b'p'; 513],
            true,
            Some(KeyRefusal::PassphraseLength),
        ),
        (KeyFormat::Passphrase, b"eight888", true, None),
        (KeyFormat::Passphrase, &[b'p'; 512], true, None),
        (KeyFormat::Passphrase, b"short", false, None),
        (KeyFormat::Passphrase, &[b'p'; 513], false, None),
    ];
    for (format, material, new, refusal) in cases {
        let got = match derive("tank/enc", format, material, SALT, 1, new) {
            Ok(_) => None,
            Err(Error::KeyRefused { reason, .. }) => Some(reason),
            Err(e) => panic!("{e:?}"),
        };
        assert_eq!(got, refusal, "{format:?} of {} bytes, new: {new}", material.len());
    }
}

#[test]
fn a_raw_key_is_taken_whole_from_a_file_read_for_one_byte_more_than_it_has() {
    if !secret_memory() {
        return;
    }
    let exact = KeyFile::new("raw-exact", &[b'\n'; 32]);
    let long = KeyFile::new("raw-long", &[b'\n'; 40]);
    let material = read("tank/enc", &exact.location(), KeyFormat::Raw).unwrap();
    assert_eq!(material.key(KeyFormat::Raw), &[b'\n'; 32]);
    let material = read("tank/enc", &long.location(), KeyFormat::Raw).unwrap();
    assert_eq!(material.key(KeyFormat::Raw).len(), 33);
}

#[test]
fn of_a_hex_key_or_a_passphrase_only_the_first_line_counts_whether_given_or_read() {
    if !secret_memory() {
        return;
    }
    let mut lines = PASSPHRASE.to_vec();
    lines.extend_from_slice(b"\nsecond line\n");
    let file = KeyFile::new("lines", &lines);
    let read = read("tank/enc", &file.location(), KeyFormat::Passphrase).unwrap();
    for material in [Material::Given(&lines), read] {
        for format in [KeyFormat::Hex, KeyFormat::Passphrase] {
            assert_eq!(material.key(format), PASSPHRASE, "{format:?}");
        }
    }
}

#[test]
fn only_absolute_file_locations_are_read() {
    for location in ["prompt", "none", "https://example.com/key", "file://relative/key"] {
        assert_eq!(
            reason(read("tank/enc", location, KeyFormat::Passphrase).map(drop)),
            KeyRefusal::UnsupportedLocation(location.to_owned())
        );
    }
}

#[test]
fn key_material_read_from_a_file_is_held_in_secret_memory() {
    if !secret_memory() {
        return;
    }
    let file = KeyFile::new("mapped", PASSPHRASE);
    let material = read("tank/enc", &file.location(), KeyFormat::Passphrase).unwrap();
    let addr = material.key(KeyFormat::Passphrase).as_ptr() as usize;
    assert!(in_secret_memory(addr));
}

#[cfg(target_arch = "x86_64")]
mod stack {
    use std::process::Command;

    use super::*;

    const PROBE: &str = "TRUENAS_RLIBZFS_STACK_PROBE";
    const WITHOUT_SHA_EXTENSIONS: &str = ":~0x20000000";
    const PASSPHRASE: &[u8] = b"correct horse battery staple";
    const MARKER: [u8; 16] = *b"a returned frame";

    #[inline(never)]
    fn dead_stack(len: usize) -> Vec<u8> {
        let here = 0u8;
        let top = std::hint::black_box(std::ptr::addr_of!(here)) as usize;
        truenas_zfs_ioctl::testing::own_memory(top - len, len).unwrap()
    }

    #[inline(never)]
    fn at_depth(depth: usize, f: &mut dyn FnMut()) {
        std::hint::black_box([depth; 2]);
        if depth == 0 { f() } else { at_depth(depth - 1, f) }
    }

    fn schedules_of_the_hmac_keys() -> Vec<[u8; 16]> {
        let mut schedules = Vec::new();
        for pad in [0x36, 0x5c] {
            let mut block = [0u8; 64];
            block[..PASSPHRASE.len()].copy_from_slice(PASSPHRASE);
            block.iter_mut().for_each(|b| *b ^= pad);
            for k in [0, 0x5a82_7999] {
                let mut words = [0u8; 16];
                for (word, bytes) in words.chunks_mut(4).zip(block.chunks(4)) {
                    let w = u32::from_be_bytes(bytes.try_into().unwrap()).wrapping_add(k);
                    word.copy_from_slice(&w.to_le_bytes());
                }
                schedules.push(words);
            }
        }
        schedules
    }

    #[test]
    fn a_passphrase_leaves_no_sha1_schedule_of_its_hmac_keys_on_the_stack() {
        if std::env::var_os(PROBE).is_none() {
            let name = concat!(
                module_path!(),
                "::a_passphrase_leaves_no_sha1_schedule_of_its_hmac_keys_on_the_stack"
            );
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name.split_once("::").unwrap().1, "--test-threads=1"])
                .env(PROBE, "1")
                .env("OPENSSL_ia32cap", WITHOUT_SHA_EXTENSIONS)
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success() && stdout.contains("1 passed"), "{stdout}{stderr}");
            return;
        }
        let schedules = schedules_of_the_hmac_keys();
        let probe = std::thread::Builder::new().stack_size(1 << 20).spawn(move || {
            at_depth(8, &mut || {
                let marker = MARKER;
                std::hint::black_box(&marker);
            });
            let dead = dead_stack(64 << 10);
            assert!(dead.windows(16).any(|w| w == MARKER), "the probe saw no returned frame");
            let mut left = Vec::new();
            for depth in 0..24 {
                let mut state = super::super::secret_memory(pbkdf2::STATE_LEN).unwrap();
                let mut key = [0u8; 32];
                at_depth(depth, &mut || {
                    pbkdf2::hmac_sha1(&mut state, PASSPHRASE, b"saltsalt", 1000, &mut key).unwrap();
                });
                let dead = dead_stack(64 << 10);
                if schedules
                    .iter()
                    .any(|schedule| dead.windows(16).any(|w| w == &schedule[..]))
                {
                    left.push(depth);
                }
            }
            left
        });
        assert_eq!(
            probe.unwrap().join().unwrap(),
            [0usize; 0],
            "depths that left a schedule"
        );
    }
}
