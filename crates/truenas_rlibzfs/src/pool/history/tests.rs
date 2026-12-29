// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CString;

use truenas_zfs_ioctl::Ioc;

use super::*;

fn record(time: u64, payload: usize) -> NvList {
    let mut list = NvList::new();
    list.push("history time", NvValue::Uint64(time)).unwrap();
    list.push_string("history command", &"x".repeat(payload)).unwrap();
    list
}

#[test]
fn pairs_of_an_unknown_name_an_unexpected_type_or_bytes_that_are_not_utf8_are_kept_in_other() {
    let mut list = NvList::new();
    list.push("history time", NvValue::Uint64(7)).unwrap();
    list.push("history txg", NvValue::Int64(9)).unwrap();
    list.push("history who", NvValue::Uint64(0)).unwrap();
    list.push(
        "history hostname",
        NvValue::String(CString::new(vec![0xff, b'h']).unwrap()),
    )
    .unwrap();
    list.push("future key", NvValue::Boolean).unwrap();
    list.push_string("ioctl", "snapshot").unwrap();
    list.push("in_nvl", NvValue::Nvlist(record(3, 1))).unwrap();
    list.push("errno", NvValue::Int64(-2)).unwrap();
    let got = HistoryRecord::new(list);
    assert_eq!(got.time, Some(7));
    assert_eq!(got.txg, None);
    assert_eq!(got.who, Some(0));
    assert_eq!(got.host, None);
    assert_eq!(got.ioctl.as_deref(), Some("snapshot"));
    assert_eq!(got.input, Some(record(3, 1)));
    assert_eq!(got.errno, Some(-2));
    let other: Vec<&str> = got.other.iter().map(|p| p.name().to_str().unwrap()).collect();
    assert_eq!(other, ["history txg", "history hostname", "future key"]);
}

#[test]
fn a_repeated_name_leaves_its_first_value_in_the_field_and_the_repeat_in_other() {
    let mut list = NvList::new();
    list.push_string("history command", "first").unwrap();
    list.push_string("history command", "second").unwrap();
    list.push("history time", NvValue::Int64(1)).unwrap();
    list.push("history time", NvValue::Uint64(2)).unwrap();
    list.push("history time", NvValue::Uint64(3)).unwrap();
    let got = HistoryRecord::new(list);
    assert_eq!((got.command.as_deref(), got.time), (Some("first"), Some(2)));
    let other: Vec<String> = got
        .other
        .iter()
        .map(|p| format!("{}={:?}", p.name().to_str().unwrap(), p.value()))
        .collect();
    assert_eq!(
        other,
        [
            r#"history command=String("second")"#,
            "history time=Int64(1)",
            "history time=Uint64(3)"
        ]
    );
}

fn logged(time: u64, name: &str, text: &[u8]) -> Vec<u8> {
    let mut list = NvList::new();
    list.push("history time", time).unwrap();
    list.push(name, NvValue::String(CString::new(text).unwrap())).unwrap();
    let bytes = list.pack_native().unwrap();
    [&(bytes.len() as u64).to_le_bytes(), bytes.as_slice()].concat()
}

#[test]
fn internal_records_come_only_when_asked_for_and_commands_that_are_not_utf8_and_errors_always() {
    let mut log = [
        logged(1, "history command", b"zpool create tank sda"),
        logged(2, "internal_name", b"create"),
        logged(3, "history command", b"zfs create tank/\xff"),
        logged(4, "ioctl", b"snapshot"),
        logged(5, "history command", b"zfs destroy tank/a"),
    ]
    .concat();
    log.pop();
    let zfs = Zfs::fake(move |ioc, cmd, _, dst| {
        assert_eq!(ioc, Ioc::PoolGetHistory);
        let rest = &log[cmd.zc_history_offset as usize..];
        dst[..rest.len()].copy_from_slice(rest);
        cmd.zc_history_len = rest.len() as u64;
        cmd.zc_history_offset = log.len() as u64;
        Ok(())
    });
    let times = |include_internal| -> Vec<Option<u64>> {
        let args = PoolHistoryArgs {
            pool: "tank",
            include_internal,
            ..PoolHistoryArgs::default()
        };
        let records = zfs.pool_history(&args).unwrap();
        records.map(|record| record.ok()?.time).collect()
    };
    assert_eq!(times(false), [Some(1), Some(3), None]);
    assert_eq!(times(true), [Some(1), Some(2), Some(3), Some(4), None]);
}
