// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Decodes any text as a resume token, and the token the kernel would write of the fields drawn from the input,
//! which must decode to those fields.

#![no_main]

mod zlib;

use libfuzzer_sys::fuzz_target;
use truenas_nvpair::{NvList, NvValue};
use truenas_rlibzfs::ResumeToken;
use zlib::stored;

const FLAGS: [&str; 5] = ["largeblockok", "embedok", "compressok", "rawok", "savedok"];

/// The token of `list` as `get_receive_resume_token_impl` writes it, with its list in stored blocks.
fn token_of(list: &NvList) -> String {
    let packed = list.pack_native().unwrap();
    let compressed = stored(&packed);
    let checksum = compressed.chunks_exact(4).fold(0u64, |a, word| {
        a.wrapping_add(u64::from(u32::from_ne_bytes(word.try_into().unwrap())))
    });
    let hex: String = compressed.iter().map(|b| format!("{b:02x}")).collect();
    format!("1-{checksum:x}-{:x}-{hex}", packed.len())
}

fuzz_target!(|data: &[u8]| {
    let _ = ResumeToken::decode(&String::from_utf8_lossy(data));
    let Some((fields, rest)) = data.split_first_chunk::<41>() else {
        return;
    };
    let word = |i: usize| u64::from_le_bytes(fields[i * 8..i * 8 + 8].try_into().unwrap());
    let bits = fields[40];
    let name: String = rest.iter().take(200).map(|b| char::from(b'a' + b % 26)).collect();
    let to_name = format!("p/{name}@s");
    let mut list = NvList::new();
    for (i, field) in ["object", "offset", "bytes", "toguid", "fromguid"]
        .into_iter()
        .enumerate()
    {
        if field != "fromguid" || bits & 1 != 0 {
            list.push(field, word(i)).unwrap();
        }
    }
    for (i, flag) in FLAGS.into_iter().enumerate() {
        if bits & (2 << i) != 0 {
            list.push(flag, NvValue::Boolean).unwrap();
        }
    }
    list.push_string("toname", &to_name).unwrap();
    let token = ResumeToken::decode(&token_of(&list)).unwrap();
    assert_eq!(token.to_name, to_name);
    assert_eq!(
        [token.object, token.offset, token.bytes, token.to_guid],
        [word(0), word(1), word(2), word(3)]
    );
    assert_eq!(
        token.from_guid,
        Some(word(4)).filter(|&guid| bits & 1 != 0 && guid != 0)
    );
    let flags = [
        token.large_blocks,
        token.embed_data,
        token.compressed,
        token.raw,
        token.saved,
    ];
    for (i, set) in flags.into_iter().enumerate() {
        assert_eq!(set, bits & (2 << i) != 0, "{}", FLAGS[i]);
    }
});
