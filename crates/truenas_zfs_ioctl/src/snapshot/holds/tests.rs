// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::error::Errno;
use crate::testing::{Sent, put_nvlist, recording};

fn kernel(skipped: &'static [&'static str]) -> (ZfsDevice, Sent) {
    recording(move |_, cmd, dst| {
        let mut errors = NvList::new();
        for &name in skipped {
            errors.push(name, Errno::ENOENT.0).unwrap();
        }
        put_nvlist(cmd, dst, &errors)
    })
}

#[test]
fn holds_go_as_tags_by_snapshot_with_the_cleanup_descriptor_and_the_skipped_come_back() {
    let (dev, sent) = kernel(&["tank/gone@s"]);
    let cleanup = dev.cleanup_fd().unwrap();
    let skipped = dev
        .hold(&HoldArgs {
            holds: &[("tank/a@s", "keep"), ("tank/gone@s", "keep")],
            cleanup: Some(cleanup.as_fd()),
        })
        .unwrap();
    assert_eq!(skipped, ["tank/gone@s"]);
    let (ioc, pool, list) = sent.lock().unwrap().pop().unwrap();
    assert_eq!((ioc, pool.as_str()), (Ioc::Hold, "tank"));
    let holds: &NvList = list.lookup("holds").unwrap();
    assert_eq!(holds.lookup::<&str>("tank/a@s").unwrap(), "keep");
    assert_eq!(holds.lookup::<&str>("tank/gone@s").unwrap(), "keep");
    assert_eq!(list.lookup::<i32>("cleanup_fd").unwrap(), cleanup.as_fd().as_raw_fd());
}

#[test]
fn a_release_sends_each_tag_as_a_name_and_returns_what_the_kernel_skipped() {
    let (dev, sent) = kernel(&["tank/a@s#gone"]);
    let skipped = dev
        .release(&ReleaseArgs {
            holds: &[("tank/a@s", &["keep", "gone"])],
        })
        .unwrap();
    assert_eq!(skipped, ["tank/a@s#gone"]);
    let (ioc, pool, list) = sent.lock().unwrap().pop().unwrap();
    assert_eq!((ioc, pool.as_str()), (Ioc::Release, "tank"));
    let tags: &NvList = list.lookup("tank/a@s").unwrap();
    assert_eq!(
        tags.iter()
            .map(|pair| (pair.name_str().unwrap(), pair.value().clone()))
            .collect::<Vec<_>>(),
        [("keep", NvValue::Boolean), ("gone", NvValue::Boolean)]
    );
}

#[test]
fn a_release_names_each_snapshot_once_with_each_tag_once_since_the_kernel_counts_a_repeated_tag_twice() {
    let (dev, sent) = kernel(&[]);
    dev.release(&ReleaseArgs {
        holds: &[
            ("tank/a@s", &["keep", "keep"]),
            ("tank/b@s", &["x"]),
            ("tank/a@s", &["more", "keep"]),
        ],
    })
    .unwrap();
    let (_, _, list) = sent.lock().unwrap().pop().unwrap();
    let released = |list: &NvList| -> Vec<(String, Vec<String>)> {
        list.iter()
            .map(|pair| {
                let NvValue::Nvlist(tags) = pair.value() else {
                    panic!("not a list of tags")
                };
                let tags = tags.iter().map(|tag| tag.name_str().unwrap().to_owned()).collect();
                (pair.name_str().unwrap().to_owned(), tags)
            })
            .collect()
    };
    assert_eq!(
        released(&list),
        [
            ("tank/a@s".to_owned(), vec!["keep".to_owned(), "more".to_owned()]),
            ("tank/b@s".to_owned(), vec!["x".to_owned()])
        ]
    );
}
