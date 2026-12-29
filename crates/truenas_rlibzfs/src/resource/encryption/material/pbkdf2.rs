// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(unsafe_code)]

use std::ffi::c_int;
use std::mem::{MaybeUninit, align_of, size_of};

use openssl::error::ErrorStack;
use openssl_sys::{SHA_CTX, SHA1_Final, SHA1_Init, SHA1_Update};
use truenas_ros::secrets::SecretMem;

const BLOCK_LEN: usize = 64;
const DIGEST_LEN: usize = 20;
const IPAD: u8 = 0x36;
const OPAD: u8 = 0x5c;
const CTX_WORDS: usize = size_of::<SHA_CTX>() / size_of::<u32>();
const BURN_WORDS: usize = (16 << 10) / size_of::<u64>();

const _: () = assert!(size_of::<SHA_CTX>() == CTX_WORDS * size_of::<u32>());
const _: () = assert!(align_of::<SHA_CTX>() == align_of::<u32>());

/// A `SHA_CTX` as its words, so that a context is copied straight from one place in the state to another, where a
/// cloned `SHA_CTX` may pass through the stack.
type Ctx = [u32; CTX_WORDS];

#[repr(C)]
struct State {
    inner: Ctx,
    outer: Ctx,
    work: Ctx,
    pad: [u8; BLOCK_LEN],
    u: [u8; DIGEST_LEN],
    t: [u8; DIGEST_LEN],
}

pub(crate) const STATE_LEN: usize = size_of::<State>();

/// Derives `key` with PBKDF2-HMAC-SHA1 (RFC 8018, section 5.2) as `PKCS5_PBKDF2_HMAC_SHA1` derives it, without that
/// call, which copies the passphrase into OpenSSL's heap. OpenSSL only hashes here, on contexts in `mem`, so the keyed
/// HMAC states and every digest stay in secret memory. OpenSSL's SHA-1 block functions leave each block's message
/// schedule in their stack frames (`sha1_block_data_order_avx2`, `crypto/sha/asm/sha1-x86_64.pl`). For the HMAC keys
/// that schedule holds the passphrase, so the stack below is cleared afterwards.
pub(crate) fn hmac_sha1(
    mem: &mut SecretMem,
    passphrase: &[u8],
    salt: &[u8],
    iterations: u32,
    key: &mut [u8],
) -> Result<(), ErrorStack> {
    let derived = derive(mem, passphrase, salt, iterations, key);
    burn_stack();
    derived
}

fn derive(
    mem: &mut SecretMem,
    passphrase: &[u8],
    salt: &[u8],
    iterations: u32,
    key: &mut [u8],
) -> Result<(), ErrorStack> {
    let s = state(mem);
    s.pad = [0; BLOCK_LEN];
    if passphrase.len() > BLOCK_LEN {
        init(&mut s.work)?;
        update(&mut s.work, passphrase)?;
        finish(&mut s.work, s.pad.first_chunk_mut().expect("a block holds a digest"))?;
    } else {
        s.pad[..passphrase.len()].copy_from_slice(passphrase);
    }
    s.pad.iter_mut().for_each(|b| *b ^= IPAD);
    init(&mut s.inner)?;
    update(&mut s.inner, &s.pad)?;
    s.pad.iter_mut().for_each(|b| *b ^= IPAD ^ OPAD);
    init(&mut s.outer)?;
    update(&mut s.outer, &s.pad)?;
    for (block, out) in (1u32..).zip(key.chunks_mut(DIGEST_LEN)) {
        s.work = s.inner;
        update(&mut s.work, salt)?;
        update(&mut s.work, &block.to_be_bytes())?;
        finish(&mut s.work, &mut s.u)?;
        s.work = s.outer;
        update(&mut s.work, &s.u)?;
        finish(&mut s.work, &mut s.u)?;
        s.t = s.u;
        for _ in 1..iterations {
            s.work = s.inner;
            update(&mut s.work, &s.u)?;
            finish(&mut s.work, &mut s.u)?;
            s.work = s.outer;
            update(&mut s.work, &s.u)?;
            finish(&mut s.work, &mut s.u)?;
            s.t.iter_mut().zip(&s.u).for_each(|(t, u)| *t ^= u);
        }
        out.copy_from_slice(&s.t[..out.len()]);
    }
    Ok(())
}

#[inline(never)]
fn burn_stack() {
    let mut stack = MaybeUninit::<[u64; BURN_WORDS]>::uninit();
    let words = stack.as_mut_ptr().cast::<u64>();
    for at in 0..BURN_WORDS {
        // SAFETY: `at` is inside the array that `words` points at.
        unsafe { words.add(at).write_volatile(0) };
    }
    std::hint::black_box(&mut stack);
}

fn state(mem: &mut SecretMem) -> &mut State {
    let bytes = mem.as_mut_slice();
    assert!(bytes.len() >= STATE_LEN && bytes.as_ptr().cast::<State>().is_aligned());
    // SAFETY: the region is long and aligned enough for a State, which holds only words and bytes, so whatever it holds
    // is one, and the borrow of `mem` makes this the only reference to it.
    unsafe { &mut *bytes.as_mut_ptr().cast::<State>() }
}

fn init(ctx: &mut Ctx) -> Result<(), ErrorStack> {
    // SAFETY: a context is the words of a SHA_CTX, which SHA1_Init fills.
    done(unsafe { SHA1_Init(ctx.as_mut_ptr().cast()) })
}

fn update(ctx: &mut Ctx, data: &[u8]) -> Result<(), ErrorStack> {
    // SAFETY: as for `init`, and SHA1_Update reads `data` for its length.
    done(unsafe { SHA1_Update(ctx.as_mut_ptr().cast(), data.as_ptr().cast(), data.len()) })
}

fn finish(ctx: &mut Ctx, digest: &mut [u8; DIGEST_LEN]) -> Result<(), ErrorStack> {
    // SAFETY: as for `init`, and SHA1_Final writes the 20 bytes of a digest.
    done(unsafe { SHA1_Final(digest.as_mut_ptr(), ctx.as_mut_ptr().cast()) })
}

fn done(ret: c_int) -> Result<(), ErrorStack> {
    if ret == 1 { Ok(()) } else { Err(ErrorStack::get()) }
}
