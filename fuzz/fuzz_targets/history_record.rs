// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

//! Splits lists of names a history record may hold, with values of each type, into a record's fields, and checks that
//! every pair lands in one field or in `other`, and that a field holds the first pair of its name that fits it.

#![no_main]

use std::ffi::CString;

use libfuzzer_sys::fuzz_target;
use truenas_nvpair::{NvList, NvValue};
use truenas_rlibzfs::HistoryRecord;
use truenas_rlibzfs::fuzz::history::record;

const NAMES: [&str; 19] = [
    "history time",
    "history command",
    "history who",
    "history hostname",
    "history zone",
    "history txg",
    "history internal event",
    "history internal str",
    "internal_name",
    "dsname",
    "dsid",
    "ioctl",
    "in_nvl",
    "out_nvl",
    "out_size",
    "errno",
    "elapsed_ns",
    "unknown",
    "history",
];

#[derive(Clone, Copy)]
enum Kind {
    Number,
    Signed,
    Text,
    List,
}

fn fits(kind: Kind, value: &NvValue) -> bool {
    match (kind, value) {
        (Kind::Number, NvValue::Uint64(_)) | (Kind::Signed, NvValue::Int64(_)) | (Kind::List, NvValue::Nvlist(_)) => {
            true
        }
        (Kind::Text, NvValue::String(s)) => s.to_str().is_ok(),
        _ => false,
    }
}

fn fields(r: &HistoryRecord) -> Vec<(&'static str, Kind, NvValue)> {
    let text = |s: &Option<String>| s.as_ref().map(|s| NvValue::String(CString::new(s.as_str()).unwrap()));
    let all = [
        ("history time", Kind::Number, r.time.map(NvValue::Uint64)),
        ("history command", Kind::Text, text(&r.command)),
        ("history who", Kind::Number, r.who.map(NvValue::Uint64)),
        ("history hostname", Kind::Text, text(&r.host)),
        ("history zone", Kind::Text, text(&r.zone)),
        ("history txg", Kind::Number, r.txg.map(NvValue::Uint64)),
        (
            "history internal event",
            Kind::Number,
            r.internal_event.map(NvValue::Uint64),
        ),
        ("history internal str", Kind::Text, text(&r.internal_str)),
        ("internal_name", Kind::Text, text(&r.internal_name)),
        ("dsname", Kind::Text, text(&r.resource)),
        ("dsid", Kind::Number, r.resource_id.map(NvValue::Uint64)),
        ("ioctl", Kind::Text, text(&r.ioctl)),
        ("in_nvl", Kind::List, r.input.clone().map(NvValue::Nvlist)),
        ("out_nvl", Kind::List, r.output.clone().map(NvValue::Nvlist)),
        ("out_size", Kind::Signed, r.output_size.map(NvValue::Int64)),
        ("errno", Kind::Signed, r.errno.map(NvValue::Int64)),
        ("elapsed_ns", Kind::Signed, r.elapsed_ns.map(NvValue::Int64)),
    ];
    all.into_iter()
        .filter_map(|(name, kind, value)| Some((name, kind, value?)))
        .collect()
}

fuzz_target!(|data: &[u8]| {
    let mut list = NvList::new();
    for chunk in data.chunks_exact(3) {
        let (name, byte) = (NAMES[usize::from(chunk[0]) % NAMES.len()], chunk[2]);
        let value = match chunk[1] % 6 {
            0 => NvValue::Uint64(u64::from(byte)),
            1 => NvValue::Int64(i64::from(byte)),
            2 => NvValue::String(CString::new([b'a' + byte % 26]).unwrap()),
            3 => NvValue::String(CString::new([0x80 | byte]).unwrap()),
            4 => {
                let mut inner = NvList::new();
                inner.push("x", NvValue::Uint64(u64::from(byte))).unwrap();
                NvValue::Nvlist(inner)
            }
            _ => NvValue::Boolean,
        };
        list.push(name, value).unwrap();
    }
    let input: Vec<(String, NvValue)> = list
        .iter()
        .map(|p| (p.name().to_string_lossy().into_owned(), p.value().clone()))
        .collect();
    let record = record(list);
    let fields = fields(&record);
    for (name, kind, value) in &fields {
        let first = input.iter().find(|(n, v)| n == name && fits(*kind, v));
        assert_eq!(
            first.map(|(_, v)| v),
            Some(value),
            "{name} does not hold its first pair that fits it"
        );
    }
    let key = |name: &str, value: &NvValue| (name.to_owned(), format!("{value:?}"));
    let mut sent: Vec<_> = input.iter().map(|(n, v)| key(n, v)).collect();
    let mut kept: Vec<_> = fields.iter().map(|(n, _, v)| key(n, v)).collect();
    kept.extend(record.other.iter().map(|p| key(&p.name().to_string_lossy(), p.value())));
    sent.sort();
    kept.sort();
    assert_eq!(sent, kept, "a pair was lost or made up");
});
