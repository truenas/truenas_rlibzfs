// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt::Write;

/// The longest line logged, in bytes, as truenas_pylibzfs cuts its lines (`PYMAXHISTORYLEN`, `src/common/utils.c`).
const MAX_LINE: usize = 4095;

pub(crate) fn line(prefix: &str, text: &str) -> String {
    let mut line = format!("{prefix}{text}");
    line.truncate(line.floor_char_boundary(MAX_LINE));
    line
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Json {
    Text(String),
    Number(u64),
}

/// Names with their values, in the JSON that `nvlist_print_json` prints in a UTF-8 locale
/// (`lib/libnvpair/libnvpair_json.c`).
pub(crate) fn json_object<'a>(pairs: impl IntoIterator<Item = (&'a str, Json)>) -> String {
    let mut out = String::from("{");
    for (at, (name, value)) in pairs.into_iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        json_string(&mut out, name);
        out.push(':');
        match value {
            Json::Text(text) => json_string(&mut out, &text),
            Json::Number(n) => write!(out, "{n}").expect("writing to a String"),
        }
    }
    out.push('}');
    out
}

/// A JSON string in 7-bit ASCII, with the characters beyond the Basic Multilingual Plane left out, as
/// `nvlist_print_json_string` writes it.
fn json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\u{20}'..='\u{7f}' => out.push(c),
            '\u{0}'..='\u{1f}' | '\u{80}'..='\u{ffff}' => {
                write!(out, "\\u{:04x}", u32::from(c)).expect("writing to a String");
            }
            _ => {}
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests;
