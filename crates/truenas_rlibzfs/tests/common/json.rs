// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use truenas_rlibzfs::truenas_nvpair::{NvList, NvValue};

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(String),
    String(String),
    Array(Vec<Json>),
    Object(BTreeMap<String, Json>),
}

impl Json {
    pub fn parse(text: &str) -> Json {
        let mut parser = Parser {
            bytes: text.as_bytes(),
            at: 0,
        };
        let value = parser.value();
        parser.space();
        assert_eq!(parser.at, parser.bytes.len(), "trailing text after the JSON value");
        value
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(map) => map.get(key),
            _ => None,
        }
    }

    pub fn object(&self) -> &BTreeMap<String, Json> {
        match self {
            Json::Object(map) => map,
            other => panic!("{other:?} is not an object"),
        }
    }

    pub fn from_nvlist(list: &NvList) -> Json {
        Json::Object(
            list.iter()
                .map(|pair| {
                    (
                        pair.name().to_str().unwrap().to_owned(),
                        Json::from_nvvalue(pair.value()),
                    )
                })
                .collect(),
        )
    }

    pub fn from_nvvalue(value: &NvValue) -> Json {
        fn numbers<T: ToString>(values: &[T]) -> Json {
            Json::Array(values.iter().map(|n| Json::Number(n.to_string())).collect())
        }
        let text = |s: &std::ffi::CStr| Json::String(s.to_str().unwrap().to_owned());
        match value {
            NvValue::Boolean => Json::Bool(true),
            NvValue::BooleanValue(b) => Json::Bool(*b),
            NvValue::Byte(n) | NvValue::Uint8(n) => Json::Number(n.to_string()),
            NvValue::Int8(n) => Json::Number(n.to_string()),
            NvValue::Int16(n) => Json::Number(n.to_string()),
            NvValue::Uint16(n) => Json::Number(n.to_string()),
            NvValue::Int32(n) => Json::Number(n.to_string()),
            NvValue::Uint32(n) => Json::Number(n.to_string()),
            NvValue::Int64(n) | NvValue::Hrtime(n) => Json::Number(n.to_string()),
            NvValue::Uint64(n) => Json::Number(n.to_string()),
            NvValue::Double(n) => Json::Number(format!("{n:?}")),
            NvValue::String(s) => text(s),
            NvValue::BooleanArray(values) => Json::Array(values.iter().map(|b| Json::Bool(*b)).collect()),
            NvValue::ByteArray(values) | NvValue::Uint8Array(values) => numbers(values),
            NvValue::Int8Array(values) => numbers(values),
            NvValue::Int16Array(values) => numbers(values),
            NvValue::Uint16Array(values) => numbers(values),
            NvValue::Int32Array(values) => numbers(values),
            NvValue::Uint32Array(values) => numbers(values),
            NvValue::Int64Array(values) => numbers(values),
            NvValue::Uint64Array(values) => numbers(values),
            NvValue::StringArray(values) => Json::Array(values.iter().map(text).collect()),
            NvValue::Nvlist(list) => Json::from_nvlist(list),
            NvValue::NvlistArray(lists) => Json::Array(lists.iter().map(Json::from_nvlist).collect()),
        }
    }

    pub fn text(&self) -> String {
        match self {
            Json::Number(n) | Json::String(n) => n.clone(),
            Json::Bool(b) => b.to_string(),
            other => panic!("{other:?} is not a scalar"),
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn space(&mut self) {
        while self.at < self.bytes.len() && self.bytes[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    fn eat(&mut self, byte: u8) {
        self.space();
        assert_eq!(
            self.bytes.get(self.at),
            Some(&byte),
            "expected {:?} at {}",
            byte as char,
            self.at
        );
        self.at += 1;
    }

    fn peek(&mut self) -> u8 {
        self.space();
        *self.bytes.get(self.at).expect("the JSON text ends early")
    }

    fn value(&mut self) -> Json {
        match self.peek() {
            b'{' => {
                self.at += 1;
                let mut map = BTreeMap::new();
                if self.peek() == b'}' {
                    self.at += 1;
                    return Json::Object(map);
                }
                loop {
                    let key = self.string();
                    self.eat(b':');
                    map.insert(key, self.value());
                    match self.peek() {
                        b',' => self.at += 1,
                        _ => break,
                    }
                }
                self.eat(b'}');
                Json::Object(map)
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                if self.peek() == b']' {
                    self.at += 1;
                    return Json::Array(items);
                }
                loop {
                    items.push(self.value());
                    match self.peek() {
                        b',' => self.at += 1,
                        _ => break,
                    }
                }
                self.eat(b']');
                Json::Array(items)
            }
            b'"' => Json::String(self.string()),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'n' => self.word("null", Json::Null),
            _ => {
                let start = self.at;
                while self.at < self.bytes.len()
                    && matches!(self.bytes[self.at], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
                {
                    self.at += 1;
                }
                assert!(self.at > start, "unexpected {:?} at {start}", self.bytes[start] as char);
                Json::Number(String::from_utf8(self.bytes[start..self.at].to_vec()).unwrap())
            }
        }
    }

    fn word(&mut self, word: &str, value: Json) -> Json {
        assert!(
            self.bytes[self.at..].starts_with(word.as_bytes()),
            "expected {word} at {}",
            self.at
        );
        self.at += word.len();
        value
    }

    fn string(&mut self) -> String {
        self.eat(b'"');
        let mut out = Vec::new();
        loop {
            let byte = self.bytes[self.at];
            self.at += 1;
            match byte {
                b'"' => break,
                b'\\' => {
                    let escaped = self.bytes[self.at];
                    self.at += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'u' => {
                            let hex = std::str::from_utf8(&self.bytes[self.at..self.at + 4]).unwrap();
                            self.at += 4;
                            let c = char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap_or('\u{fffd}');
                            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
        String::from_utf8(out).unwrap()
    }
}
