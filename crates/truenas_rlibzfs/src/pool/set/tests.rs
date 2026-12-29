// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::testing::put_nvlist;
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;

fn refusal(property: &str, value: impl Into<NewValue>) -> PropertyRefusal {
    match SetPoolPropertiesArgs::new("tank").set(property, value) {
        Err(Error::PropertyRefused { reason, .. }) => reason,
        other => panic!("{other:?}"),
    }
}

#[test]
fn pool_properties_set_only_at_import_or_never_or_hidden_are_refused() {
    assert_eq!(refusal("altroot", "/mnt"), PropertyRefusal::ImportOnly);
    assert_eq!(refusal("readonly", "on"), PropertyRefusal::ImportOnly);
    assert_eq!(refusal("tname", "other"), PropertyRefusal::Unknown);
    assert_eq!(refusal("size", 1), PropertyRefusal::Readonly);
    assert_eq!(refusal("feature@zstd_compress", "enabled"), PropertyRefusal::Unknown);
}

#[test]
fn a_pool_user_property_takes_no_text_longer_than_libzfs_takes() {
    assert_eq!(refusal("org.example:shelf", "x".repeat(8192)), PropertyRefusal::TooLong);
    assert_eq!(refusal("compatibility", 1), PropertyRefusal::NeedsText);
    assert!(
        SetPoolPropertiesArgs::new("tank")
            .set("org.example:shelf", "x".repeat(8191))
            .is_ok()
    );
}

#[test]
fn an_ashift_or_bootfs_the_kernel_would_store_unchecked_is_refused() {
    for ashift in [1, 8, 17, 64] {
        assert!(
            matches!(refusal("ashift", ashift), PropertyRefusal::BadValue(_)),
            "{ashift}"
        );
    }
    for ashift in [0, 9, 12, 16] {
        assert!(
            SetPoolPropertiesArgs::new("tank").set("ashift", ashift).is_ok(),
            "{ashift}"
        );
    }
    for bootfs in [
        "other/fs",
        "tankx/fs",
        "tank@snap",
        "tank/a$b",
        "tank/fs#mark",
        "/tank/fs",
        "tank/fs/",
    ] {
        assert!(
            matches!(refusal("bootfs", bootfs), PropertyRefusal::BadValue(_)),
            "{bootfs}"
        );
    }
    for bootfs in ["", "tank", "tank/fs", "tank/fs@snap", "tank/%recv"] {
        assert!(
            SetPoolPropertiesArgs::new("tank").set("bootfs", bootfs).is_ok(),
            "{bootfs}"
        );
    }
}

#[test]
fn a_comment_with_a_character_libzfs_does_not_print_is_refused_though_the_kernel_takes_latin_1() {
    for comment in ["caf\u{e9}", "tab\there", "bell\u{7}", "del\u{7f}"] {
        assert!(
            matches!(refusal("comment", comment), PropertyRefusal::BadValue(_)),
            "{comment:?}"
        );
    }
    for comment in ["", " shelf 3, slot ~12 ", "a-z_A-Z.0-9!\"#$%&'()*+,/:;<=>?@[\\]^`{|}"] {
        assert!(
            SetPoolPropertiesArgs::new("tank").set("comment", comment).is_ok(),
            "{comment:?}"
        );
    }
}

#[test]
fn dedup_table_quota_takes_auto_and_none_as_libzfs_sends_them() {
    for (value, number) in [("auto", u64::MAX), ("none", 0)] {
        let mut args = SetPoolPropertiesArgs::new("tank");
        args.set("dedup_table_quota", value).unwrap();
        assert_eq!(
            args.changes.get("dedup_table_quota"),
            Some(&NewValue::Number(number)),
            "{value}"
        );
    }
}

#[test]
fn an_unknown_feature_is_refused_in_a_local_compatibility_file_and_taken_in_a_distributed_one() {
    let root = truenas_ros::tempdir().unwrap();
    let (sysconf, data) = (root.path().join("etc"), root.path().join("share"));
    for (dir, name) in [(&sysconf, "local"), (&data, "shipped")] {
        std::fs::create_dir(dir).unwrap();
        std::fs::write(dir.join(name), "async_destroy\nfrom_a_newer_zfs\n").unwrap();
    }
    assert!(matches!(
        compatibility_verdict(load_compat("local", &sysconf, &data)),
        Err(PropertyRefusal::BadValue(_))
    ));
    assert!(compatibility_verdict(load_compat("shipped", &sysconf, &data)).is_ok());
}

#[test]
fn a_compatibility_or_cachefile_the_kernel_would_take_but_not_use_is_refused_before_anything_is_set() {
    let dir = truenas_ros::tempdir().unwrap();
    let dir_name = dir.path().to_str().unwrap().to_owned();
    std::fs::write(dir.path().join("unknown"), "async_destroy\nno_such_feature\n").unwrap();
    std::fs::write(dir.path().join("known"), "async_destroy\n").unwrap();
    let sets = Arc::new(Mutex::new(0));
    let seen = Arc::clone(&sets);
    let zfs = Zfs::fake(move |ioc, _, _, _| {
        *seen.lock().unwrap() += usize::from(ioc == Ioc::PoolSetProps);
        Ok(())
    });
    let attempt = |property: &str, value: &str| {
        let mut args = SetPoolPropertiesArgs::new("tank");
        args.set(property, value).unwrap();
        zfs.set_pool_properties(&args)
    };
    let refused = [
        ("compatibility", format!("{dir_name}/missing")),
        ("compatibility", ",".to_owned()),
        ("compatibility", format!("{dir_name}/unknown")),
        ("cachefile", "zpool.cache".to_owned()),
        ("cachefile", format!("{dir_name}/")),
        ("cachefile", format!("{dir_name}/..")),
        ("cachefile", format!("{dir_name}/missing/zpool.cache")),
        ("cachefile", format!("{dir_name}/known/zpool.cache")),
    ];
    for (property, value) in &refused {
        match attempt(property, value) {
            Err(Error::PropertyRefused {
                reason: PropertyRefusal::BadValue(_),
                ..
            }) => {}
            other => panic!("{property}={value}: {other:?}"),
        }
    }
    assert_eq!(*sets.lock().unwrap(), 0);
    let taken = [
        ("compatibility", format!("{dir_name}/known")),
        ("compatibility", "off".to_owned()),
        ("compatibility", "legacy".to_owned()),
        ("cachefile", format!("{dir_name}/zpool.cache")),
        ("cachefile", "/zpool.cache".to_owned()),
        ("cachefile", "none".to_owned()),
        ("cachefile", String::new()),
    ];
    for (property, value) in &taken {
        attempt(property, value).unwrap_or_else(|e| panic!("{property}={value}: {e:?}"));
    }
    assert_eq!(*sets.lock().unwrap(), taken.len());
}

#[test]
fn features_and_properties_are_sent_in_one_list_with_a_feature_as_zero_under_feature_at_its_name() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let zfs = Zfs::fake(move |ioc, _, src, _| {
        seen.lock().unwrap().push((ioc, NvList::unpack(src).unwrap()));
        Ok(())
    });
    let mut args = SetPoolPropertiesArgs::new("tank");
    args.enable_feature("zstd_compress")
        .unwrap()
        .set("autotrim", "on")
        .unwrap();
    zfs.set_pool_properties(&args).unwrap();
    let mut expected = NvList::new();
    expected.push("feature@zstd_compress", 0u64).unwrap();
    expected.push("autotrim", 1u64).unwrap();
    assert_eq!(*sent.lock().unwrap(), [(Ioc::PoolSetProps, expected)]);
    assert!(
        SetPoolPropertiesArgs::new("tank")
            .enable_feature("org.openzfs@x")
            .is_err()
    );
}

#[test]
fn a_cachefile_given_with_other_properties_is_sent_alone_after_them_since_the_kernel_drops_it_from_a_longer_list() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let zfs = Zfs::fake(move |ioc, _, src, _| {
        let list = NvList::unpack(src).unwrap();
        let refused = list.lookup::<&str>("comment").ok() == Some("refused");
        seen.lock().unwrap().push((ioc, list));
        if refused { Err(Errno::EINVAL) } else { Ok(()) }
    });
    let list = |pairs: &[(&str, NewValue)]| {
        let mut list = NvList::new();
        for (name, value) in pairs {
            match value {
                NewValue::Number(n) => list.push(name, *n).unwrap(),
                NewValue::Text(text) => list.push_string(name, text).unwrap(),
            }
        }
        list
    };
    let set = |pairs: &[(&str, &str)]| {
        let mut args = SetPoolPropertiesArgs::new("tank");
        for (property, value) in pairs {
            args.set(property, *value).unwrap();
        }
        let result = zfs.set_pool_properties(&args);
        (result, std::mem::take(&mut *sent.lock().unwrap()))
    };
    let text = |s: &str| NewValue::Text(s.to_owned());
    let (result, calls) = set(&[("comment", "shelf"), ("cachefile", "none"), ("autotrim", "on")]);
    result.unwrap();
    assert_eq!(
        calls,
        [
            (
                Ioc::PoolSetProps,
                list(&[("comment", text("shelf")), ("autotrim", NewValue::Number(1))])
            ),
            (Ioc::PoolSetProps, list(&[("cachefile", text("none"))])),
        ]
    );
    let (result, calls) = set(&[("cachefile", "")]);
    result.unwrap();
    assert_eq!(calls, [(Ioc::PoolSetProps, list(&[("cachefile", text(""))]))]);
    let (result, calls) = set(&[("cachefile", "none"), ("comment", "refused")]);
    assert_eq!(result.unwrap_err().errno(), Some(Errno::EINVAL));
    assert_eq!(calls, [(Ioc::PoolSetProps, list(&[("comment", text("refused"))]))]);
}

#[test]
fn a_set_of_user_properties_alone_is_logged_as_truenas_pylibzfs_logs_its_user_property_set() {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&lines);
    let zfs = Zfs::fake_logging(Some("p: "), move |ioc, cmd, src, dst| {
        if ioc != Ioc::LogHistory {
            return Ok(());
        }
        let list = NvList::unpack(src).unwrap();
        seen.lock()
            .unwrap()
            .push(list.lookup::<&str>("message").unwrap().to_owned());
        put_nvlist(cmd, dst, &NvList::new())
    });
    let set = |pairs: &[(&str, &str)], feature: Option<&str>| {
        let mut args = SetPoolPropertiesArgs::new("tank");
        for (property, value) in pairs {
            args.set(property, *value).unwrap();
        }
        if let Some(feature) = feature {
            args.enable_feature(feature).unwrap();
        }
        zfs.set_pool_properties(&args).unwrap();
    };
    set(&[("org.example:a", "1"), ("org.example:b", "2")], None);
    set(&[("org.example:a", "1"), ("comment", "shelf")], None);
    set(&[("org.example:a", "1")], Some("zstd_compress"));
    set(&[], None);
    assert_eq!(
        *lines.lock().unwrap(),
        [
            "p: zpool set (user properties) tank",
            "p: zpool set (properties) tank",
            "p: zpool set (properties) tank",
            "p: zpool set (properties) tank",
        ]
    );
}
