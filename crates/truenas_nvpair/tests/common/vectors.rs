// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{DecodeError, MAX_NAME_LEN, NvFlags, NvList, NvValue};

use super::{cs, hex, list};

pub const ONE_UINT64_LE: &str = r#"
    00 01 00 00                                         # native, little-endian
    00 00 00 00  01 00 00 00                            # version 0, NV_UNIQUE_NAME
    20 00 00 00  02 00 00 00  01 00 00 00  08 00 00 00  # size 32, name size 2, 1 element, UINT64
    61 00 00 00 00 00 00 00                             # "a"
    01 00 00 00 00 00 00 00                             # 1
    00 00 00 00                                         # end
"#;

pub const ONE_UINT64_BE: &str = r#"
    00 00 00 00                                         # native, big-endian
    00 00 00 00  00 00 00 01                            # version 0, NV_UNIQUE_NAME
    00 00 00 20  00 02 00 00  00 00 00 01  00 00 00 08  # size 32, name size 2, 1 element, UINT64
    61 00 00 00 00 00 00 00                             # "a"
    00 00 00 00 00 00 00 01                             # 1
    00 00 00 00                                         # end
"#;

pub const NESTED: &str = r#"
    00 01 00 00  00 00 00 00  01 00 00 00
    30 00 00 00  06 00 00 00  01 00 00 00  13 00 00 00  # size 48, NVLIST
    63 68 69 6c 64 00 00 00                             # "child"
    00 00 00 00  01 00 00 00                            # nvlist_t: version 0, NV_UNIQUE_NAME
    00 00 00 00 00 00 00 00  00 00 00 00  00 00 00 00   # nvl_priv, nvl_flag, nvl_pad
    20 00 00 00  02 00 00 00  01 00 00 00  08 00 00 00  # child: UINT64
    78 00 00 00 00 00 00 00                             # "x"
    01 00 00 00 00 00 00 00
    30 00 00 00  06 00 00 00  01 00 00 00  13 00 00 00  # child: NVLIST
    67 72 61 6e 64 00 00 00                             # "grand"
    00 00 00 00  01 00 00 00
    00 00 00 00 00 00 00 00  00 00 00 00  00 00 00 00
    20 00 00 00  02 00 00 00  01 00 00 00  09 00 00 00  # grand: STRING
    79 00 00 00 00 00 00 00                             # "y"
    7a 00 00 00 00 00 00 00                             # "z"
    00 00 00 00                                         # end of grand
    00 00 00 00                                         # end of child
    20 00 00 00  06 00 00 00  01 00 00 00  08 00 00 00  # UINT64
    61 66 74 65 72 00 00 00                             # "after"
    02 00 00 00 00 00 00 00
    00 00 00 00
"#;

pub const ARRAYS: &str = r#"
    00 01 00 00  00 00 00 00  00 00 00 00               # no flags
    30 00 00 00  03 00 00 00  02 00 00 00  11 00 00 00  # size 48, 2 elements, STRING_ARRAY
    73 61 00 00 00 00 00 00                             # "sa"
    00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00    # slots
    61 62 00 00 00 00 00 00                             # "ab", ""
    58 00 00 00  03 00 00 00  02 00 00 00  14 00 00 00  # size 88, 2 elements, NVLIST_ARRAY
    6e 61 00 00 00 00 00 00                             # "na"
    00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00    # slots
    00 00 00 00  01 00 00 00                            # nvlist_t 0: NV_UNIQUE_NAME
    00 00 00 00 00 00 00 00  00 00 00 00  00 00 00 00
    00 00 00 00  00 00 00 00                            # nvlist_t 1: no flags
    00 00 00 00 00 00 00 00  00 00 00 00  00 00 00 00
    18 00 00 00  02 00 00 00  00 00 00 00  01 00 00 00  # list 0: size 24, 0 elements, BOOLEAN
    74 00 00 00 00 00 00 00                             # "t"
    00 00 00 00                                         # end of list 0
    00 00 00 00                                         # end of list 1
    20 00 00 00  03 00 00 00  01 00 00 00  15 00 00 00  # BOOLEAN_VALUE
    62 76 00 00 00 00 00 00                             # "bv"
    00 00 00 00 00 00 00 00                             # B_FALSE
    00 00 00 00
"#;

pub const DUPLICATES: &str = r#"
    00 01 00 00  00 00 00 00  01 00 00 00
    20 00 00 00  02 00 00 00  01 00 00 00  08 00 00 00  # UINT64
    6b 00 00 00 00 00 00 00                             # "k"
    01 00 00 00 00 00 00 00
    20 00 00 00  02 00 00 00  01 00 00 00  09 00 00 00  # STRING
    6b 00 00 00 00 00 00 00                             # "k"
    73 00 00 00 00 00 00 00                             # "s"
    00 00 00 00
"#;

pub const ONE_UINT64_XDR: &str = r#"
    01 01 00 00                                         # XDR, packed on a little-endian machine
    00 00 00 00  00 00 00 01                            # version 0, NV_UNIQUE_NAME
    00 00 00 20  00 00 00 20                            # 32 bytes encoded, 32 in memory
    00 00 00 01  61 00 00 00                            # "a"
    00 00 00 08  00 00 00 01                            # UINT64, 1 element
    00 00 00 00  00 00 00 01                            # 1
    00 00 00 00  00 00 00 00                            # end
"#;

pub const EMPTY_ARRAY_XDR: &str = r#"
    01 01 00 00  00 00 00 00  00 00 00 01
    00 00 00 1c  00 00 00 18                            # 28 bytes encoded, though 24 follow; 24 in memory
    00 00 00 01  65 00 00 00                            # "e"
    00 00 00 10  00 00 00 00                            # UINT64_ARRAY, no elements, so no count
    00 00 00 00  00 00 00 00                            # end
    00 00 00 00                                         # the count that nvlist_size makes room for
"#;

pub const PAIR: usize = 12;
pub const NAME_SZ: usize = PAIR + 4;
pub const RESERVE: usize = PAIR + 6;
pub const NELEM: usize = PAIR + 8;
pub const TYPE: usize = PAIR + 12;
pub const NAME: usize = PAIR + 16;
pub const VALUE: usize = PAIR + 24;
pub const END: usize = PAIR + 32;

pub const X_PAIR: usize = 12;
pub const X_SIZE: usize = X_PAIR + 4;
pub const X_NAME: usize = X_PAIR + 8;
pub const X_TYPE: usize = X_PAIR + 16;
pub const X_NELEM: usize = X_PAIR + 20;
pub const X_VALUE: usize = X_PAIR + 24;
pub const X_END: usize = X_PAIR + 32;

pub fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_be_bytes()).collect()
}

pub fn xdr_string(s: &[u8]) -> Vec<u8> {
    let mut b = words(&[s.len() as u32]);
    b.extend_from_slice(s);
    b.resize(b.len().next_multiple_of(4), 0);
    b
}

pub fn xdr_pair(name: &[u8], code: i32, nelem: i32, size: i32, value: &[u8]) -> Vec<u8> {
    let name = xdr_string(name);
    let mut b = words(&[(16 + name.len() + value.len()) as u32, size as u32]);
    b.extend_from_slice(&name);
    b.extend_from_slice(&words(&[code as u32, nelem as u32]));
    b.extend_from_slice(value);
    b
}

pub fn xdr(pairs: &[Vec<u8>]) -> Vec<u8> {
    let mut b = hex("01 01 00 00  00 00 00 00  00 00 00 01");
    pairs.iter().for_each(|p| b.extend_from_slice(p));
    b.extend_from_slice(&[0; 8]);
    b
}

pub fn xdr_patched(edits: &[(usize, &[u8])]) -> Vec<u8> {
    let mut b = hex(ONE_UINT64_XDR);
    for (at, bytes) in edits {
        b[*at..*at + bytes.len()].copy_from_slice(bytes);
    }
    b
}

pub fn xdr_chain(levels: usize) -> Vec<u8> {
    let mut b = hex("01 01 00 00  00 00 00 00  00 00 00 01");
    for _ in 0..levels {
        b.extend_from_slice(&xdr_pair(b"c", 19, 1, 48, &words(&[0, 1])));
    }
    for _ in 0..=levels {
        b.extend_from_slice(&[0; 8]);
    }
    b
}

fn packed(pairs: Vec<(&str, NvValue)>) -> Vec<u8> {
    list(NvFlags::UNIQUE_NAME, pairs).pack_native().unwrap()
}

pub fn one_uint64() -> NvList {
    list(NvFlags::UNIQUE_NAME, vec![("a", NvValue::Uint64(1))])
}

pub fn nested() -> NvList {
    let grand = list(NvFlags::UNIQUE_NAME, vec![("y", NvValue::String(cs("z")))]);
    let child = list(
        NvFlags::UNIQUE_NAME,
        vec![("x", NvValue::Uint64(1)), ("grand", NvValue::Nvlist(grand))],
    );
    list(
        NvFlags::UNIQUE_NAME,
        vec![("child", NvValue::Nvlist(child)), ("after", NvValue::Uint64(2))],
    )
}

pub fn arrays() -> NvList {
    let first = list(NvFlags::UNIQUE_NAME, vec![("t", NvValue::Boolean)]);
    list(
        NvFlags::NONE,
        vec![
            ("sa", NvValue::StringArray([cs("ab"), cs("")].into_iter().collect())),
            (
                "na",
                NvValue::NvlistArray(vec![first, NvList::with_flags(NvFlags::NONE)]),
            ),
            ("bv", NvValue::BooleanValue(false)),
        ],
    )
}

pub fn patched(edits: &[(usize, &[u8])]) -> Vec<u8> {
    let mut b = hex(ONE_UINT64_LE);
    for (at, bytes) in edits {
        b[*at..*at + bytes.len()].copy_from_slice(bytes);
    }
    b
}

pub fn chain(levels: usize) -> Vec<u8> {
    let mut b = hex("00 01 00 00  00 00 00 00  01 00 00 00");
    let pair = hex(r#"
        30 00 00 00  02 00 00 00  01 00 00 00  13 00 00 00
        63 00 00 00 00 00 00 00
        00 00 00 00  01 00 00 00  00 00 00 00 00 00 00 00  00 00 00 00 00 00 00 00
    "#);
    for _ in 0..levels {
        b.extend_from_slice(&pair);
    }
    for _ in 0..=levels {
        b.extend_from_slice(&[0; 4]);
    }
    b
}

pub struct Malformed {
    pub name: &'static str,
    pub bytes: Vec<u8>,
    pub error: DecodeError,
    pub libnvpair_accepts: bool,
}

fn padded_arrays(pairs: u32) -> Vec<Vec<u8>> {
    (0..pairs)
        .map(|i| {
            let nelem = 7 * (pairs - i) as i32 - 5;
            xdr_pair(format!("{i:04}").as_bytes(), 16, nelem, 24 + 8 * nelem, &words(&[0]))
        })
        .collect()
}

pub fn malformed() -> Vec<Malformed> {
    use DecodeError::*;
    let full = hex(ONE_UINT64_LE);
    let bad = |name, bytes, error| Malformed {
        name,
        bytes,
        error,
        libnvpair_accepts: false,
    };
    let mut oversized = patched(&[(PAIR, &[40])]);
    oversized.splice(END..END, [0; 8]);
    let mut embedded_version = chain(1);
    embedded_version[VALUE] = 3;
    let mut xdr_embedded_version = xdr_chain(1);
    xdr_embedded_version[X_VALUE + 3] = 3;
    vec![
        bad("shorter than a header", full[..11].to_vec(), Truncated { offset: 0 }),
        bad("pair past the buffer", full[..40].to_vec(), BadSize { offset: PAIR }),
        bad("no terminator", full[..END].to_vec(), Truncated { offset: END }),
        bad("cut terminator", full[..END + 2].to_vec(), Truncated { offset: END }),
        bad("unknown encoding", patched(&[(0, &[7])]), UnsupportedEncoding(7)),
        bad("endian byte 2", patched(&[(1, &[2])]), BadEndian(2)),
        Malformed {
            name: "top-level version 1",
            bytes: patched(&[(4, &[1])]),
            error: UnsupportedVersion { offset: 4, version: 1 },
            libnvpair_accepts: true,
        },
        bad(
            "negative pair size",
            patched(&[(PAIR, &[0xff; 4])]),
            BadSize { offset: PAIR },
        ),
        bad(
            "pair smaller than any pair",
            patched(&[(PAIR, &[16])]),
            BadSize { offset: PAIR },
        ),
        bad(
            "pair too small for its value",
            patched(&[(PAIR, &[24])]),
            BadSize { offset: PAIR },
        ),
        bad("pair larger than its value", oversized, BadSize { offset: PAIR }),
        bad("empty name", patched(&[(NAME_SZ, &[0, 0])]), BadName { offset: PAIR }),
        bad("unterminated name", patched(&[(NAME, b"ab")]), BadName { offset: PAIR }),
        bad(
            "NUL inside the name",
            patched(&[(NAME_SZ, &[3])]),
            BadName { offset: PAIR },
        ),
        bad(
            "name longer than the pair",
            patched(&[(NAME_SZ, &[100])]),
            BadName { offset: PAIR },
        ),
        bad(
            "negative name size",
            patched(&[(NAME_SZ, &[0xff, 0xff])]),
            BadName { offset: PAIR },
        ),
        bad(
            "type 0",
            patched(&[(TYPE, &[0])]),
            UnknownType { offset: PAIR, code: 0 },
        ),
        bad(
            "type 28",
            patched(&[(TYPE, &[28])]),
            UnknownType { offset: PAIR, code: 28 },
        ),
        bad(
            "type -1",
            patched(&[(TYPE, &[0xff; 4])]),
            UnknownType { offset: PAIR, code: -1 },
        ),
        bad(
            "scalar with two elements",
            patched(&[(NELEM, &[2])]),
            BadCount { offset: PAIR },
        ),
        bad(
            "scalar with no element",
            patched(&[(NELEM, &[0])]),
            BadCount { offset: PAIR },
        ),
        bad(
            "array with a negative count",
            patched(&[(TYPE, &[16]), (NELEM, &[0xff; 4])]),
            BadCount { offset: PAIR },
        ),
        bad(
            "boolean with an element",
            patched(&[(TYPE, &[1])]),
            BadCount { offset: PAIR },
        ),
        bad(
            "boolean_t of 2",
            patched(&[(TYPE, &[21]), (VALUE, &[2])]),
            BadValue { offset: PAIR },
        ),
        bad(
            "unterminated string",
            patched(&[(TYPE, &[9]), (VALUE, b"abcdefgh")]),
            BadValue { offset: PAIR },
        ),
        bad("nested past the userland depth", chain(101), TooDeep),
        bad(
            "embedded version 3",
            embedded_version,
            UnsupportedVersion {
                offset: VALUE,
                version: 3,
            },
        ),
        Malformed {
            name: "XDR top-level version 1",
            bytes: xdr_patched(&[(7, &[1])]),
            error: UnsupportedVersion { offset: 4, version: 1 },
            libnvpair_accepts: true,
        },
        bad(
            "XDR pair smaller than any pair",
            xdr_patched(&[(X_SIZE + 3, &[23])]),
            BadSize { offset: X_PAIR },
        ),
        bad(
            "XDR pair larger than the rest of the stream allows",
            xdr(&[xdr_pair(b"a", 16, 3, 48, &words(&[0]))]),
            BadSize { offset: X_PAIR },
        ),
        bad(
            "XDR name longer than its pair, past a NUL",
            xdr(&[xdr_pair(b"a\0bcdefghijklmno", 8, 1, 32, &words(&[0, 1]))]),
            BadName { offset: X_PAIR },
        ),
        bad(
            "XDR boolean with an element",
            xdr_patched(&[(X_TYPE + 3, &[1])]),
            BadCount { offset: X_PAIR },
        ),
        bad(
            "XDR array with a negative count",
            xdr_patched(&[(X_TYPE + 3, &[16]), (X_NELEM, &[0xff; 4])]),
            BadCount { offset: X_PAIR },
        ),
        bad(
            "XDR boolean_t of 2",
            xdr_patched(&[(X_TYPE + 3, &[21]), (X_VALUE + 3, &[2])]),
            BadValue { offset: X_PAIR },
        ),
        bad(
            "XDR boolean array element of 2",
            xdr(&[xdr_pair(b"a", 24, 2, 32, &words(&[2, 1, 2]))]),
            BadValue { offset: X_PAIR },
        ),
        bad(
            "XDR array count past what its pair holds",
            xdr(&[xdr_pair(b"a", 25, 1, 32, &words(&[9, 1, 2, 3, 4, 5, 6, 7, 8, 9]))]),
            BadCount { offset: X_PAIR },
        ),
        bad(
            "XDR string longer than its pair, past a NUL",
            xdr(&[xdr_pair(b"s", 9, 1, 32, &xdr_string(b"a\0cdefgh"))]),
            BadSize { offset: X_PAIR },
        ),
        bad(
            "XDR empty array whose pair holds a value",
            xdr(&[xdr_pair(b"a", 16, 0, 32, &[])]),
            BadSize { offset: X_PAIR },
        ),
        bad("XDR nested past the userland depth", xdr_chain(101), TooDeep),
        Malformed {
            name: "XDR embedded version 3",
            bytes: xdr_embedded_version,
            error: UnsupportedVersion {
                offset: X_VALUE,
                version: 3,
            },
            libnvpair_accepts: true,
        },
        bad(
            "XDR list without its end",
            hex(ONE_UINT64_XDR)[..X_END].to_vec(),
            Truncated { offset: X_END },
        ),
        bad(
            "XDR name longer than nvp_name_sz can describe",
            xdr(&[xdr_pair(&[b'n'; MAX_NAME_LEN + 1], 8, 1, 32792, &words(&[0, 1]))]),
            BadName { offset: X_PAIR },
        ),
        Malformed {
            name: "XDR arrays that each claim the native size the rest of the stream allows",
            bytes: xdr(&padded_arrays(200)),
            error: BadSize { offset: X_PAIR + 28 },
            libnvpair_accepts: true,
        },
    ]
}

pub struct Noncanonical {
    pub name: &'static str,
    pub bytes: Vec<u8>,
    pub canonical: Vec<u8>,
}

pub fn noncanonical() -> Vec<Noncanonical> {
    let one = hex(ONE_UINT64_LE);
    let case = |name, bytes, canonical| Noncanonical { name, bytes, canonical };
    let string = |value: &[u8; 8]| patched(&[(TYPE, &[9]), (VALUE, value)]);
    let mut trailing = one.clone();
    trailing.extend_from_slice(&[0xde, 0xad]);
    let mut embedded = hex(NESTED);
    embedded[40..44].copy_from_slice(&[0xf5, 0, 0, 0]);
    embedded[44..60].fill(0xaa);
    let flags = patched(&[(8, &[0x01, 0x01])]);
    let mut xdr_trailing = hex(ONE_UINT64_XDR);
    xdr_trailing.extend_from_slice(&[0xde, 0xad]);
    let mut xdr_embedded = xdr_chain(1);
    xdr_embedded[X_VALUE + 7] = 0xf5;
    let uint64 = |name: &[u8]| xdr(&[xdr_pair(name, 8, 1, 32, &words(&[0, 1]))]);
    let strings = [cs("a"), cs("vwxyz")].into_iter().collect();
    vec![
        case("bytes after the list", trailing, one.clone()),
        case("header reserved bytes set", patched(&[(2, &[5, 6])]), one.clone()),
        case("pair reserve set", patched(&[(RESERVE, &[1, 2])]), one.clone()),
        case("name padding set", patched(&[(NAME + 2, &[0xaa; 6])]), one.clone()),
        case("string padding set", string(b"abc\0efgh"), string(b"abc\0\0\0\0\0")),
        case("embedded header garbage", embedded, hex(NESTED)),
        case("top-level flags kept raw", flags.clone(), flags.clone()),
        case("duplicate names kept", hex(DUPLICATES), hex(DUPLICATES)),
        case(
            "XDR header bytes after the encoding ignored",
            xdr_patched(&[(1, &[7, 5, 6])]),
            one.clone(),
        ),
        case(
            "XDR encoded size ignored",
            xdr_patched(&[(X_PAIR, &[0xde, 0xad, 0xbe, 0xef])]),
            one.clone(),
        ),
        case(
            "XDR name padding set",
            xdr_patched(&[(X_NAME + 5, &[0xaa; 3])]),
            one.clone(),
        ),
        case("XDR name cut at its NUL", uint64(b"a\0bcdefghijklmn"), one.clone()),
        case(
            "XDR name as long as nvp_name_sz can describe",
            xdr(&[xdr_pair(&[b'n'; MAX_NAME_LEN], 8, 1, 32792, &words(&[0, 1]))]),
            packed(vec![("n".repeat(MAX_NAME_LEN).as_str(), NvValue::Uint64(1))]),
        ),
        case(
            "XDR string cut at its NUL",
            xdr(&[xdr_pair(b"s", 9, 1, 32, &xdr_string(b"a\0cdefg"))]),
            packed(vec![("s", NvValue::String(cs("a")))]),
        ),
        case(
            "XDR string array elements cut at their NULs leave the rest of the room",
            xdr(&[xdr_pair(
                b"sa",
                17,
                2,
                48,
                &[xdr_string(b"a\0bcd"), xdr_string(b"vwxyz")].concat(),
            )]),
            packed(vec![("sa", NvValue::StringArray(strings))]),
        ),
        case(
            "XDR empty strings, which take more room in memory than in the stream",
            xdr(&[xdr_pair(b"a", 17, 9, 112, &words(&[0; 9]))]),
            packed(vec![(
                "a",
                NvValue::StringArray(std::iter::repeat_n(cs(""), 9).collect()),
            )]),
        ),
        case(
            "XDR char words keep their low byte",
            xdr(&[
                xdr_pair(b"u", 23, 1, 32, &words(&[0xffff_ff80])),
                xdr_pair(b"i", 25, 2, 32, &words(&[2, 0x180, 0x1234_56ff])),
            ]),
            packed(vec![
                ("u", NvValue::Uint8(0x80)),
                ("i", NvValue::Int8Array(vec![-128, -1])),
            ]),
        ),
        case(
            "XDR short words keep their low half",
            xdr(&[
                xdr_pair(b"i", 3, 1, 32, &words(&[0x0001_8000])),
                xdr_pair(b"u", 12, 1, 32, &words(&[1, 0xffff_0001])),
            ]),
            packed(vec![
                ("i", NvValue::Int16(i16::MIN)),
                ("u", NvValue::Uint16Array(vec![1])),
            ]),
        ),
        case(
            "XDR array elements past the pair's count dropped",
            xdr(&[xdr_pair(b"a", 25, 1, 32, &words(&[8, 1, 2, 3, 4, 5, 6, 7, 8]))]),
            packed(vec![("a", NvValue::Int8Array(vec![1]))]),
        ),
        case(
            "XDR boolean array elements past the pair's count unchecked",
            xdr(&[xdr_pair(b"a", 24, 1, 32, &words(&[2, 1, 2]))]),
            packed(vec![("a", NvValue::BooleanArray(vec![true]))]),
        ),
        case(
            "XDR array elements the pair lacks zeroed",
            xdr(&[xdr_pair(b"a", 16, 2, 40, &words(&[1, 0, 5]))]),
            packed(vec![("a", NvValue::Uint64Array(vec![5, 0]))]),
        ),
        case("XDR embedded flags masked", xdr_embedded, chain(1)),
        case("XDR top-level flags kept raw", xdr_patched(&[(10, &[1, 1])]), flags),
        case(
            "XDR duplicate names kept",
            xdr(&[
                xdr_pair(b"k", 8, 1, 32, &words(&[0, 1])),
                xdr_pair(b"k", 9, 1, 32, &xdr_string(b"s")),
            ]),
            hex(DUPLICATES),
        ),
        case("XDR bytes after the list", xdr_trailing, one.clone()),
    ]
}
