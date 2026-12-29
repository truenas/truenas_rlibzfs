// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

/// A number in at most five characters, with the unit of its power of 1024, as `zfs_nicenum_format` makes it
/// (`lib/libzutil/zutil_nicenum.c`).
pub(crate) fn nicenum(n: u64, bytes: bool) -> String {
    let units = [if bytes { "B" } else { "" }, "K", "M", "G", "T", "P", "E"];
    let mut index = 0;
    let mut whole = n;
    while whole >= 1024 && index < units.len() - 1 {
        whole /= 1024;
        index += 1;
    }
    let base = 1u64 << (10 * index);
    if index == 0 || n.is_multiple_of(base) {
        return format!("{whole}{}", units[index]);
    }
    let value = n as f64 / base as f64;
    let mut text = String::new();
    for precision in (0..=2).rev() {
        text = format!("{value:.precision$}{}", units[index]);
        if text.len() <= 5 {
            break;
        }
    }
    text
}
