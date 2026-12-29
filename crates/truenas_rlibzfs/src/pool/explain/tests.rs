// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::BTreeMap;

use truenas_zfs_ioctl::Ioc;
use truenas_zfs_ioctl::testing::{enum_body, zfs_source};

use super::*;

const TYPOS: [(&str, &str); 3] = [
    ("using zpool online'", "using 'zpool online'"),
    ("To correct theissue", "To correct the issue"),
    ("If preservingthe", "If preserving the"),
];

#[derive(Debug, PartialEq)]
pub(crate) enum Token {
    Str(String),
    Ident(String),
    Punct(char),
}

pub(crate) fn lex(src: &str) -> Vec<Token> {
    let b = src.as_bytes();
    let (mut i, mut out) = (0, Vec::new());
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
        } else if b[i..].starts_with(b"/*") {
            i += 2 + src[i + 2..].find("*/").unwrap() + 2;
        } else if b[i..].starts_with(b"//") {
            i += src[i..].find('\n').unwrap_or(b.len() - i);
        } else if b[i] == b'"' || b[i] == b'\'' {
            let (quote, mut text) = (b[i], Vec::new());
            i += 1;
            while b[i] != quote {
                if b[i] == b'\\' {
                    text.push(match b[i + 1] {
                        b'n' => b'\n',
                        b't' => b'\t',
                        other => other,
                    });
                    i += 2;
                } else {
                    text.push(b[i]);
                    i += 1;
                }
            }
            i += 1;
            if quote == b'"' {
                out.push(Token::Str(String::from_utf8(text).unwrap()));
            }
        } else if b[i].is_ascii_alphanumeric() || b[i] == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token::Ident(src[start..i].to_owned()));
        } else {
            out.push(Token::Punct(b[i] as char));
            i += 1;
        }
    }
    out
}

pub(crate) fn body<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let from = text.find(start).unwrap_or_else(|| panic!("no {start:?}"));
    let to = from
        + text[from..]
            .find(end)
            .unwrap_or_else(|| panic!("no {end:?} after {start:?}"));
    &text[from..to]
}

fn message(tokens: &[Token], at: usize) -> String {
    assert_eq!(tokens[at + 1], Token::Punct('('));
    let mut out = String::new();
    for token in &tokens[at + 2..] {
        match token {
            Token::Punct(')') => return out,
            Token::Str(s) => out.push_str(s),
            Token::Ident(name) if name == "ZPOOL_SYSCONF_COMPAT_D" => out.push_str(SYSCONF_COMPAT_D),
            Token::Ident(name) if name == "ZPOOL_DATA_COMPAT_D" => out.push_str(DATA_COMPAT_D),
            Token::Ident(name) if name == "PRIx64" => out.push('x'),
            Token::Ident(name) if name == "TEXT_DOMAIN" => {}
            Token::Punct(',') => {}
            other => panic!("unexpected {other:?} in a message"),
        }
    }
    panic!("a message without its end")
}

pub(crate) fn messages(tokens: &[Token]) -> Vec<String> {
    let at = tokens
        .iter()
        .enumerate()
        .filter(|(_, t)| matches!(t, Token::Ident(n) if n == "gettext" || n == "dgettext"))
        .map(|(i, _)| i);
    at.map(|i| message(tokens, i)).collect()
}

fn paragraph(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Debug, Default)]
struct Printed {
    reason: String,
    action: Option<String>,
    recover: bool,
    features: bool,
}

fn printed(source: &str) -> BTreeMap<(String, Option<String>), Printed> {
    let tokens = lex(body(
        source,
        "print_status_reason(zpool_handle_t",
        "if (status[0] != 0)",
    ));
    let mut out: BTreeMap<(String, Option<String>), Printed> = BTreeMap::new();
    let (mut labels, mut erratum, mut fresh) = (Vec::<String>::new(), None::<String>, false);
    let ident = |i: usize| match tokens.get(i) {
        Some(Token::Ident(name)) => Some(name.as_str()),
        _ => None,
    };
    for i in 0..tokens.len() {
        let Some(word) = ident(i) else { continue };
        if word == "case" {
            let name = ident(i + 1).unwrap().to_owned();
            if name.starts_with("ZPOOL_ERRATA_") {
                let base = out[&(labels[0].clone(), None)].clone();
                out.insert((labels[0].clone(), Some(name.clone())), base);
                erratum = Some(name);
            } else {
                if !fresh {
                    labels.clear();
                    erratum = None;
                }
                labels.push(name);
                fresh = true;
            }
            continue;
        }
        let keys: Vec<(String, Option<String>)> = labels.iter().map(|l| (l.clone(), erratum.clone())).collect();
        let write = |f: &mut dyn FnMut(&mut Printed), out: &mut BTreeMap<_, Printed>| {
            for key in &keys {
                f(out.entry(key.clone()).or_default());
            }
        };
        match (word, ident(i + 2)) {
            ("snprintf" | "strlcat", Some(buffer)) => {
                fresh = false;
                let at = (i..).find(|&j| ident(j) == Some("gettext")).unwrap();
                let text = message(&tokens, at);
                let append = word == "strlcat";
                write(
                    &mut |p| match buffer {
                        "status" if append => p.reason.push_str(&text),
                        "status" => p.reason = text.clone(),
                        "action" => p.action = Some(text.clone()),
                        other => panic!("a message for {other}"),
                    },
                    &mut out,
                );
            }
            ("zpool_explain_recover", _) => {
                fresh = false;
                write(&mut |p| p.recover = true, &mut out);
            }
            ("zpool_collect_unsup_feat", _) => {
                fresh = false;
                write(&mut |p| p.features = true, &mut out);
            }
            _ => {}
        }
    }
    out
}

fn c_name(status: PoolStatus) -> String {
    let mut out = String::from("ZPOOL_STATUS_");
    for (i, c) in format!("{status:?}").chars().enumerate() {
        if c.is_ascii_uppercase() && i > 0 {
            out.push('_');
        }
        out.push(c.to_ascii_uppercase());
    }
    out
}

fn fixed(text: &str) -> String {
    let mut text = paragraph(text);
    for (typo, fix) in TYPOS {
        text = text.replace(typo, fix);
    }
    text
}

#[test]
fn every_explanation_is_what_print_status_reason_prints_with_its_typos_fixed() {
    let (Some(main), Some(pool), Some(header)) = (
        zfs_source("cmd/zpool/zpool_main.c"),
        zfs_source("lib/libzfs/libzfs_pool.c"),
        zfs_source("include/sys/fs/zfs.h"),
    ) else {
        return;
    };
    let printed = printed(&main);
    let all_text: Vec<String> = printed
        .values()
        .flat_map(|p| [paragraph(&p.reason), paragraph(p.action.as_deref().unwrap_or(""))])
        .collect();
    for (typo, _) in TYPOS {
        assert!(
            all_text.iter().any(|t| t.contains(typo)),
            "{typo:?} is no longer in print_status_reason"
        );
    }
    let errata: Vec<&str> = enum_body(&header, "typedef enum zpool_errata {", "} zpool_errata_t;")
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|w| w.starts_with("ZPOOL_ERRATA_"))
        .collect();
    let no_info = paragraph(
        messages(&lex(body(&pool, "zpool_explain_recover(libzfs", "\n}\n")))
            .last()
            .unwrap(),
    );
    assert!(main.contains(&format!("{MSG_URL}%s")));
    let mut explained = 0;
    for status in PoolStatus::ALL {
        let name = c_name(status);
        let cases: Vec<(u64, &Printed)> = if status == PoolStatus::Errata {
            errata
                .iter()
                .enumerate()
                .filter_map(|(n, e)| {
                    printed
                        .get(&(name.clone(), Some((*e).to_owned())))
                        .map(|p| (n as u64, p))
                })
                .collect()
        } else {
            printed.get(&(name.clone(), None)).map(|p| (0, p)).into_iter().collect()
        };
        if cases.is_empty() {
            assert_eq!(explain("tank", status, 0, None), None, "{name}");
            continue;
        }
        for (erratum, cli) in cases {
            let ours = explain("tank", status, erratum, None).unwrap_or_else(|| panic!("{name} {erratum}"));
            let reason = fixed(&cli.reason.replace("%d", &erratum.to_string()));
            assert_eq!(ours.reason, reason, "{name} {erratum}");
            let action = if cli.recover {
                Some(no_info.clone())
            } else {
                cli.action.as_deref().map(fixed)
            };
            assert_eq!(ours.action, action, "{name} {erratum}");
            assert_eq!(ours.url, status.msgid().map(|id| format!("{MSG_URL}{id}")), "{name}");
            explained += 1;
        }
    }
    assert_eq!(
        explained,
        printed
            .keys()
            .filter(|(s, e)| !(s.ends_with("ERRATA") && e.is_none()))
            .count()
    );
}

#[test]
fn the_recovery_sentences_are_those_of_zpool_explain_recover() {
    let Some(pool) = zfs_source("lib/libzfs/libzfs_pool.c") else {
        return;
    };
    let theirs: Vec<String> = messages(&lex(body(&pool, "zpool_explain_recover(libzfs", "\n}\n")))
        .iter()
        .map(|m| paragraph(&m.replace("%lld", "{}").replace("%s", "{}")))
        .collect();
    assert_eq!(theirs, RECOVER);
}

fn rewind(pairs: &[(&str, NvValue)]) -> NvList {
    let mut rewind = NvList::new();
    for (name, value) in pairs {
        rewind.push(name, value.clone()).unwrap();
    }
    let mut info = NvList::new();
    info.push("rewind_info", NvValue::Nvlist(rewind)).unwrap();
    info
}

#[test]
fn a_recovery_is_dated_in_utc_with_its_loss_rounded_to_minutes_and_its_errors_counted() {
    let action = |pairs: &[(&str, NvValue)]| {
        explain("tank", PoolStatus::CorruptPool, 0, Some(&rewind(pairs)))
            .unwrap()
            .action
            .unwrap()
    };
    assert_eq!(
        action(&[
            ("rewind_txg_ts", NvValue::Uint64(1_709_164_800)),
            ("seconds_of_rewind", NvValue::Int64(150)),
            ("verify_data_errors", NvValue::Uint64(1)),
        ]),
        "Recovery is possible, but will result in some data loss. Returning the pool to its state as of Thu Feb 29 \
         00:00:00 2024 UTC should correct the problem. Approximately 3 minutes of data must be discarded, \
         irreversibly. After rewind, at least one persistent user-data error will remain. Recovery can be attempted \
         by executing 'zpool clear -F tank'. A scrub of the pool is strongly recommended after recovery."
    );
    assert_eq!(
        action(&[
            ("rewind_txg_ts", NvValue::Uint64(0)),
            ("seconds_of_rewind", NvValue::Int64(120)),
            ("verify_data_errors", NvValue::Uint64(2)),
        ]),
        "Recovery is possible, but will result in some data loss. Returning the pool to its state as of Thu Jan 1 \
         00:00:00 1970 UTC should correct the problem. Approximately 120 seconds of data must be discarded, \
         irreversibly. After rewind, several persistent user-data errors will remain. Recovery can be attempted by \
         executing 'zpool clear -F tank'. A scrub of the pool is strongly recommended after recovery."
    );
    assert_eq!(
        action(&[
            ("rewind_txg_ts", NvValue::Uint64(1 << 63)),
            ("seconds_of_rewind", NvValue::Uint64(600)),
            ("verify_data_errors", NvValue::Uint64(0)),
        ]),
        "Recovery is possible, but will result in some data loss. Reverting the pool to an earlier state should \
         correct the problem. Recovery can be attempted by executing 'zpool clear -F tank'. A scrub of the pool is \
         strongly recommended after recovery."
    );
    assert_eq!(action(&[("seconds_of_rewind", NvValue::Int64(600))]), RECOVER[9]);
    let crafted = action(&[
        ("rewind_txg_ts", NvValue::Uint64(0)),
        ("seconds_of_rewind", NvValue::Int64(i64::MAX)),
    ]);
    assert!(
        crafted.contains(&format!("Approximately {} minutes", i64::MAX / 60)),
        "{crafted}"
    );
}

#[test]
fn unsupported_features_are_listed_by_name_with_their_descriptions() {
    let mut unsupported = NvList::new();
    unsupported.push_string("com.example:first", "Does a thing.").unwrap();
    unsupported.push_string("org.example:second", "").unwrap();
    let mut info = NvList::new();
    info.push("unsup_feat", NvValue::Nvlist(unsupported)).unwrap();
    let reason = explain("tank", PoolStatus::UnsupFeatRead, 0, Some(&info))
        .unwrap()
        .reason;
    assert!(
        reason.ends_with("not supported on this system: com.example:first (Does a thing.), org.example:second"),
        "{reason}"
    );
}

const HEALTHY: u64 = 7;
const DEGRADED: u64 = 6;
const CANT_OPEN: u64 = 4;
const AUX_CORRUPT_DATA: u64 = 2;

fn importable(root: (u64, u64), state: u64, errata: u64) -> PoolConfig {
    let mut stats = vec![0u64; 48];
    (stats[1], stats[2]) = root;
    let mut tree = NvList::new();
    tree.push_string("type", "root").unwrap();
    tree.push("vdev_stats", stats).unwrap();
    let mut info = NvList::new();
    info.push_string("mmp_hostname", "nas").unwrap();
    info.push("mmp_hostid", 0xabcd_u64).unwrap();
    let mut config = NvList::new();
    config.push_string("name", "tank").unwrap();
    for (name, value) in [
        ("version", 5000),
        ("pool_guid", 1),
        ("state", state),
        ("errata", errata),
    ] {
        config.push(name, value).unwrap();
    }
    config.push("load_info", info).unwrap();
    config.push("vdev_tree", tree).unwrap();
    PoolConfig::new(Ioc::PoolTryimport, &config).unwrap()
}

fn import_texts(source: &str) -> BTreeMap<Option<String>, String> {
    let tokens = lex(source);
    let mut out = BTreeMap::new();
    let (mut labels, mut fresh) = (Vec::new(), false);
    for (i, token) in tokens.iter().enumerate() {
        let Token::Ident(word) = token else { continue };
        let any_other = word == "default" || word == "else" && tokens[i + 1] == Token::Punct('{');
        if any_other || word.starts_with("ZPOOL_STATUS_") || word.starts_with("ZPOOL_ERRATA_") {
            if !fresh {
                labels.clear();
            }
            fresh = true;
            labels.push((!any_other).then(|| word.clone()));
        } else if word == "gettext" {
            fresh = false;
            let text = paragraph(&message(&tokens, i).replace("\t%s", " "));
            for label in &labels {
                out.entry(label.clone()).or_insert_with(|| text.clone());
            }
        }
    }
    out
}

#[test]
fn every_explanation_of_a_pool_not_imported_is_what_show_import_prints() {
    let (Some(main), Some(header)) = (zfs_source("cmd/zpool/zpool_main.c"), zfs_source("include/sys/fs/zfs.h")) else {
        return;
    };
    let show_import = body(
        &main,
        "show_import(nvlist_t *config, boolean_t report_error)\n{",
        "\n}\n",
    );
    let part = |start: &str, end: &str| import_texts(body(show_import, start, end));
    let reasons = part("switch (reason) {", "/*\n\t * Print out an action");
    let healthy = part(
        "if (vs->vs_state == VDEV_STATE_HEALTHY) {",
        "} else if (vs->vs_state == VDEV_STATE_DEGRADED) {",
    );
    let cannot_open = part("switch (reason) {\n\t\tcase", "/* Print the comment");
    let texts = messages(&lex(show_import));
    let with = |start: &str| {
        let found = texts.iter().map(|text| paragraph(&text.replace("\t%s", " ")));
        found.into_iter().find(|text| text.starts_with(start)).unwrap()
    };
    let degraded = with("The pool can be imported despite");
    let errata: Vec<&str> = enum_body(&header, "typedef enum zpool_errata {", "} zpool_errata_t;")
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|word| word.starts_with("ZPOOL_ERRATA_"))
        .collect();
    let never_seen = [
        PoolStatus::CorruptData,
        PoolStatus::CompatibilityErr,
        PoolStatus::IncompatibleFeat,
        PoolStatus::NonNativeAshift,
    ];
    let unexplained = [PoolStatus::RemovedDev, PoolStatus::RebuildScrub];
    for status in PoolStatus::ALL {
        let name = c_name(status);
        let printed = reasons.get(&Some(name.clone()));
        let told = |root: (u64, u64), errata: u64| explain_import(&importable(root, 1, errata), status);
        if never_seen.contains(&status) || printed.is_none() && !unexplained.contains(&status) {
            assert_eq!(told((HEALTHY, 0), 0), None, "{name}");
            continue;
        }
        let reason = match status {
            PoolStatus::RemovedDev | PoolStatus::RebuildScrub => explain("", status, 0, None).unwrap().reason,
            PoolStatus::BadGuidSum => format!("{} {}", printed.unwrap(), with("Additional devices")),
            _ => printed.unwrap().replace("%d", "1"),
        };
        let action = |texts: &BTreeMap<Option<String>, String>| {
            let text = texts.get(&Some(name.clone())).unwrap_or_else(|| &texts[&None]);
            Some(text.replace("%s (hostid=%x)", "nas (hostid=abcd)"))
        };
        let shown = told((DEGRADED, 0), 1).unwrap();
        assert_eq!(shown.reason, reason, "{name}");
        assert_eq!(shown.action.as_ref(), Some(&degraded), "{name}");
        assert_eq!(shown.url, status.msgid().map(|id| format!("{MSG_URL}{id}")), "{name}");
        assert_eq!(told((CANT_OPEN, 0), 1).unwrap().action, action(&cannot_open), "{name}");
        if status != PoolStatus::Errata {
            assert_eq!(told((HEALTHY, 0), 0).unwrap().action, action(&healthy), "{name}");
            continue;
        }
        for (number, erratum) in errata.iter().enumerate().skip(1) {
            let shown = told((HEALTHY, 0), number as u64).unwrap();
            assert_eq!(
                shown.action.as_ref(),
                healthy.get(&Some((*erratum).to_owned())),
                "{erratum}"
            );
        }
    }
    let ends = [
        (0, format!(" {}", with("The pool may be active"))),
        (1, String::new()),
        (2, format!(" {}", with("The pool was destroyed"))),
    ];
    for (state, end) in ends {
        let config = importable((CANT_OPEN, AUX_CORRUPT_DATA), state, 0);
        let shown = explain_import(&config, PoolStatus::CorruptPool).unwrap();
        assert_eq!(shown.action.unwrap(), format!("{}{end}", cannot_open[&None]), "{state}");
    }
}
