// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::collections::BTreeMap;

use common::json::Json;
use common::{Live, as_root, fixture_pools, live, pylibzfs};
use truenas_rlibzfs::truenas_nvpair::NvValue;
use truenas_rlibzfs::{HistoryRecord, PoolHistoryArgs};

const SCRIPT: &str = r#"
import json, sys, truenas_pylibzfs as z
lz, skip = z.open_handle(), sys.argv[1] == "false"
print(json.dumps({name: list(lz.open_pool(name=name).iter_history(skip_internal=skip)) for name in sys.argv[2:]}))
"#;

fn json(record: &HistoryRecord) -> Json {
    let Json::Object(mut out) = Json::from_nvlist(&record.other) else {
        unreachable!()
    };
    let numbers = [
        ("history time", record.time),
        ("history who", record.who),
        ("history txg", record.txg),
        ("history internal event", record.internal_event),
        ("dsid", record.resource_id),
    ];
    for (name, n) in numbers {
        if let Some(n) = n {
            out.insert(name.to_owned(), Json::Number(n.to_string()));
        }
    }
    let signed = [
        ("out_size", record.output_size),
        ("errno", record.errno),
        ("elapsed_ns", record.elapsed_ns),
    ];
    for (name, n) in signed {
        if let Some(n) = n {
            out.insert(name.to_owned(), Json::Number(n.to_string()));
        }
    }
    let strings = [
        ("history command", &record.command),
        ("history hostname", &record.host),
        ("history zone", &record.zone),
        ("history internal str", &record.internal_str),
        ("internal_name", &record.internal_name),
        ("dsname", &record.resource),
        ("ioctl", &record.ioctl),
    ];
    for (name, s) in strings {
        if let Some(s) = s {
            out.insert(name.to_owned(), Json::String(s.clone()));
        }
    }
    for (name, list) in [("in_nvl", &record.input), ("out_nvl", &record.output)] {
        if let Some(list) = list {
            out.insert(name.to_owned(), Json::from_nvlist(list));
        }
    }
    Json::Object(out)
}

fn program(record: &HistoryRecord) -> Option<&str> {
    match record.input.as_ref()?.get("program")? {
        NvValue::String(s) => s.to_str().ok(),
        _ => None,
    }
}

fn compared<'a>(
    live: &Live,
    pools: &'a [String],
    include_internal: bool,
) -> Option<BTreeMap<&'a str, Vec<HistoryRecord>>> {
    let read = |pool: &str| -> Vec<HistoryRecord> {
        let args = PoolHistoryArgs {
            pool,
            include_internal,
            ..PoolHistoryArgs::default()
        };
        let records = live.zfs.pool_history(&args).unwrap();
        records.map(Result::unwrap).collect()
    };
    let records: BTreeMap<&str, _> = pools.iter().map(|pool| (pool.as_str(), read(pool))).collect();
    let flag = include_internal.to_string();
    let args: Vec<&str> = [flag.as_str()].into_iter().chain(records.keys().copied()).collect();
    let theirs = Json::parse(&pylibzfs(SCRIPT, &args, &[])?);
    for (pool, records) in &records {
        let Some(Json::Array(theirs)) = theirs.get(pool) else {
            panic!("{pool} has no history from truenas_pylibzfs");
        };
        let later: Vec<Json> = read(pool).iter().map(json).collect();
        let counts = (records.len(), theirs.len(), later.len());
        assert!(counts.0 <= counts.1 && counts.1 <= counts.2, "{pool}: {counts:?}");
        for (i, theirs) in theirs.iter().enumerate() {
            if let Some(ours) = records.get(i) {
                assert_eq!(&json(ours), theirs, "{pool} record {i}");
            }
            assert_eq!(&later[i], theirs, "{pool} record {i}");
        }
    }
    Some(records)
}

#[test]
fn every_history_record_matches_what_libzfs_reads() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let pools = fixture_pools(&live);
    let read = |include_internal| compared(&live, &pools, include_internal);
    let (Some(_), Some(records)) = (read(false), read(true)) else {
        return;
    };
    let all: Vec<&HistoryRecord> = records.values().flatten().collect();
    let seen = |field: fn(&HistoryRecord) -> bool| all.iter().any(|r| field(r));
    assert!(seen(|r| r.time.is_some()
        && r.host.is_some()
        && r.zone.is_some()
        && r.who.is_some()));
    assert!(seen(|r| r.command.is_some()));
    assert!(seen(|r| r.txg.is_some()
        && r.internal_str.is_some()
        && r.internal_name.is_some()));
    assert!(seen(|r| r.resource.is_some() && r.resource_id.is_some()));
    assert!(seen(|r| r.ioctl.is_some()
        && r.input.is_some()
        && r.output.is_some()
        && r.elapsed_ns.is_some()));
    assert!(
        seen(|r| r.output_size.is_some()),
        "no output too large to log was logged"
    );
    let largest = all
        .iter()
        .filter_map(|r| r.input.as_ref())
        .map(|l| l.pack_native().unwrap().len())
        .max();
    assert!(
        largest > Some(128 * 1024),
        "no record outgrows the first buffer: {largest:?}"
    );
    let programs: Vec<&str> = records[format!("{}-history", live.pool).as_str()]
        .iter()
        .filter_map(program)
        .filter_map(|p| p.lines().next())
        .collect();
    assert!(
        !programs.contains(&"-- program 1"),
        "the history did not wrap: {programs:?}"
    );
    assert!(programs.contains(&"-- program 5"), "{programs:?}");
}
