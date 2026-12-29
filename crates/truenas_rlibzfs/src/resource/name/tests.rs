// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_zfs_ioctl::testing::zfs_source;

use super::*;
use crate::pool::explain::tests::{body, lex, messages};
use crate::props::tests::proporacle;

fn verdict(name: &str) -> String {
    let (why, byte) = match entity_error(name) {
        None => ("OK", 0),
        Some(NameError::InvalidChar(c)) => ("INVALCHAR", c.to_string().as_bytes()[0]),
        Some(why) => (
            match why {
                NameError::TooLong => "TOOLONG",
                NameError::LeadingSlash => "LEADING_SLASH",
                NameError::EmptyComponent => "EMPTY_COMPONENT",
                NameError::TrailingSlash => "TRAILING_SLASH",
                NameError::MultipleDelimiters => "MULTIPLE_DELIMITERS",
                NameError::SelfReference => "SELF_REF",
                NameError::ParentReference => "PARENT_REF",
                other => panic!("entity_error gave {other:?}"),
            },
            0,
        ),
    };
    let depth = if nests_too_deep(name) { "deep" } else { "shallow" };
    format!("{why}\t{byte}\t{depth}")
}

fn names() -> Vec<String> {
    const PARTS: [&str; 18] = [
        "a", "Z", "0", "-", "_", ".", "..", ":", " ", "%", "/", "@", "#", "$", "é", "\t", "tank", "fs",
    ];
    let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut names: Vec<String> = (0..20_000)
        .map(|_| {
            let parts = (next() % 9) as usize;
            (0..parts)
                .map(|_| PARTS[(next() % PARTS.len() as u64) as usize])
                .collect()
        })
        .collect();
    for len in 253..=258 {
        names.push(format!("tank/{}", "x".repeat(len - 5)));
        names.push(format!("tank/fs@{}", "x".repeat(len - 8)));
    }
    for depth in 48..=51 {
        let deep = format!("tank{}", "/x".repeat(depth));
        names.push(format!("{deep}@snap"));
        names.push(format!("{deep}#mark/x/y"));
        names.push(deep);
    }
    names
}

#[test]
fn each_name_gets_the_verdict_and_nesting_check_that_zcommon_gives_it() {
    let names = names();
    let input: String = names.iter().map(|name| format!("{name}\n")).collect();
    let Some(oracle) = proporacle(&["names"], input.as_bytes()) else {
        return;
    };
    let expected: Vec<&str> = oracle.lines().collect();
    assert_eq!(expected.len(), names.len());
    for (name, expected) in names.iter().zip(expected) {
        assert_eq!(verdict(name), expected, "{name:?}");
    }
}

#[test]
fn an_at_or_hash_the_type_does_not_take_is_refused_first_and_a_percent_only_in_a_new_name() {
    let dataset = ZfsTypes::FILESYSTEM | ZfsTypes::VOLUME;
    let long = format!("tank/{}@snap", "x".repeat(300));
    let cases = [
        (
            "tank/fs@snap",
            dataset,
            true,
            Some(NameError::UnexpectedSnapshotDelimiter),
        ),
        (
            long.as_str(),
            dataset,
            false,
            Some(NameError::UnexpectedSnapshotDelimiter),
        ),
        (
            "tank/fs",
            ZfsTypes::SNAPSHOT,
            false,
            Some(NameError::MissingSnapshotDelimiter),
        ),
        ("tank/fs", ZfsTypes::SNAPSHOT | dataset, false, None),
        (
            "tank/fs#mark",
            dataset | ZfsTypes::SNAPSHOT,
            false,
            Some(NameError::UnexpectedBookmarkDelimiter),
        ),
        (
            "tank/fs",
            ZfsTypes::BOOKMARK,
            false,
            Some(NameError::MissingBookmarkDelimiter),
        ),
        ("tank/fs#mark", ZfsTypes::BOOKMARK, false, None),
        ("tank/fs@snap", ZfsTypes::SNAPSHOT, true, None),
        ("tank/%recv", dataset, true, Some(NameError::ReservedPercent)),
        ("tank/%recv", dataset, false, None),
        ("tank/a$b", dataset, true, Some(NameError::InvalidChar('$'))),
    ];
    for (name, types, new, expected) in cases {
        assert_eq!(name_error(name, types, new), expected, "{name:?}");
    }
}

const POOL_ONLY: [&str; 2] = ["reserved disk name", "(%d) not defined"];

#[test]
fn each_reason_is_worded_as_zfs_validate_name_or_zfs_create_words_it_and_each_of_theirs_by_one() {
    let Some(source) = zfs_source("lib/libzfs/libzfs_dataset.c") else {
        return;
    };
    let validate = messages(&lex(body(&source, "\nzfs_validate_name(", "\n}\n")));
    let create = messages(&lex(body(&source, "\nzfs_create(", "\n}\n")));
    let all = [
        NameError::TooLong,
        NameError::LeadingSlash,
        NameError::EmptyComponent,
        NameError::TrailingSlash,
        NameError::InvalidChar('$'),
        NameError::ReservedPercent,
        NameError::MultipleDelimiters,
        NameError::SelfReference,
        NameError::ParentReference,
        NameError::UnexpectedSnapshotDelimiter,
        NameError::MissingSnapshotDelimiter,
        NameError::UnexpectedBookmarkDelimiter,
        NameError::MissingBookmarkDelimiter,
        NameError::TooDeep,
        NameError::NoLetter,
        NameError::Reserved,
    ];
    let words = |word: &str, why: NameError| {
        let filled = match why {
            NameError::InvalidChar(c) => word.replace("%c", &c.to_string()),
            NameError::ReservedPercent => word.replace("%c", "%"),
            _ => word.to_owned(),
        };
        filled == why.to_string()
    };
    for why in all {
        assert!(
            validate.iter().chain(&create).any(|word| words(word, why)),
            "{why} is not one of {validate:#?}"
        );
    }
    for word in validate.iter().filter(|word| !POOL_ONLY.contains(&word.as_str())) {
        let by: Vec<NameError> = all.into_iter().filter(|&why| words(word, why)).collect();
        assert_eq!(by.len(), 1, "{word:?} is worded by {by:?}");
    }
}

#[test]
fn the_public_checks_are_truenas_pylibzfs_name_is_valid_for_an_existing_resource_or_a_new_pool() {
    let resources = [
        ("tank/fs", ZfsType::Filesystem, Ok(())),
        ("tank/%recv", ZfsType::Filesystem, Ok(())),
        ("tank/fs ", ZfsType::Filesystem, Err(NameError::TrailingSpace)),
        ("tank/fs@snap ", ZfsType::Snapshot, Err(NameError::TrailingSpace)),
        ("tank/fs@snap", ZfsType::Snapshot, Ok(())),
        (
            "tank/fs@snap",
            ZfsType::Volume,
            Err(NameError::UnexpectedSnapshotDelimiter),
        ),
        ("tank/fs#mark", ZfsType::Bookmark, Ok(())),
    ];
    for (name, kind, expected) in resources {
        assert_eq!(check_resource_name(name, kind), expected, "{name:?} as {kind:?}");
    }
    let pools = [
        ("tank", Ok(())),
        ("logs", Ok(())),
        ("mirrors", Err(NameError::Reserved)),
        ("spare", Err(NameError::Reserved)),
        ("tank ", Err(NameError::TrailingSpace)),
        ("tank/fs", Err(NameError::InvalidChar('/'))),
    ];
    for (name, expected) in pools {
        assert_eq!(check_pool_name(name), expected, "{name:?}");
    }
}
