// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::path::Path;
use std::process::Command;

use common::{
    ExtraMount, Live, Scratch, ScratchPool, as_root, as_user, create_filesystem, create_snapshots, create_volume, live,
    refused_by, run,
};
use truenas_rlibzfs::{
    CreatePoolArgs, CreateResourceArgs, Device, Errno, Error, InheritResourcePropertyArgs, InheritSource, NewResource,
    NewValue, PoolProp, PoolVdevs, PropertyRefusal, SetPoolPropertiesArgs, SetResourcePropertiesArgs, VdevSpec,
    ZfsProp, features,
};
use truenas_ros::mount::{Atime, MountAttr, statmount_path};

fn get(tool: &str, target: &str, props: &str) -> Vec<String> {
    run(tool, &["get", "-Hp", "-o", "property,value,source", props, target])
        .lines()
        .map(str::to_owned)
        .collect()
}

fn attrs(path: impl AsRef<Path>) -> MountAttr {
    statmount_path(path.as_ref()).unwrap().mnt_attr.unwrap()
}

#[test]
fn native_and_user_properties_are_set_as_zfs_get_shows_them() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let fs = Scratch::create(&live, "set-native", &[]);
    let mut args = SetResourcePropertiesArgs::new(&fs.0);
    args.set(ZfsProp::Compression, "zstd-3")
        .unwrap()
        .set(ZfsProp::Quota, 64u64 << 20)
        .unwrap()
        .set(ZfsProp::Recordsize, 1u64 << 20)
        .unwrap()
        .set("org.example:owner", "alice")
        .unwrap();
    live.zfs.set_resource_properties(&args).unwrap();
    assert_eq!(
        get("zfs", &fs.0, "compression,quota,recordsize,org.example:owner"),
        [
            "compression\tzstd-3\tlocal",
            "quota\t67108864\tlocal",
            "recordsize\t1048576\tlocal",
            "org.example:owner\talice\tlocal",
        ]
    );
}

#[test]
fn a_property_the_kernel_cannot_set_is_named_and_the_others_are_set() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let fs = Scratch::create(&live, "set-partial", &[]);
    let mut args = SetResourcePropertiesArgs::new(&fs.0);
    args.set(ZfsProp::Reservation, 1u64 << 60)
        .unwrap()
        .set("org.example:owner", "bob")
        .unwrap();
    let err = live.zfs.set_resource_properties(&args).unwrap_err();
    let Error::Ioctl(truenas_rlibzfs::truenas_zfs_ioctl::Error::ItemsFailed { failed, .. }) = &err else {
        panic!("{err:?}");
    };
    assert_eq!(failed, &[("reservation".to_owned(), Errno::ENOSPC)]);
    assert_eq!(
        get("zfs", &fs.0, "reservation,org.example:owner"),
        ["reservation\t0\tdefault", "org.example:owner\tbob\tlocal"]
    );
}

#[test]
fn inheriting_goes_back_to_the_parent_or_the_received_value_as_zfs_inherit_does() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let src = Scratch::create(
        &live,
        "set-inherit-src",
        &["compression=gzip-6", "org.example:color=blue"],
    );
    create_snapshots(&live, &[&format!("{}@s", src.0)]);
    let ours = Scratch(format!("{}/set-inherit-ours", live.pool));
    let theirs = Scratch(format!("{}/set-inherit-theirs", live.pool));
    for dst in [&ours, &theirs] {
        dst.destroy();
        let pipe = format!("zfs send -p {}@s | zfs recv -u {}", src.0, dst.0);
        run("sh", &["-c", &pipe]);
        run("zfs", &["set", "compression=off", "org.example:color=red", &dst.0]);
    }
    for (property, source, flag) in [
        ("compression", InheritSource::Received, "-S"),
        ("org.example:color", InheritSource::Parent, ""),
    ] {
        let args = InheritResourcePropertyArgs {
            resource: &ours.0,
            property,
            source,
        };
        live.zfs.inherit_resource_property(&args).unwrap();
        let mut cli = vec!["inherit"];
        cli.extend((!flag.is_empty()).then_some(flag));
        cli.extend([property, &theirs.0]);
        run("zfs", &cli);
    }
    let props = "compression,org.example:color";
    assert_eq!(get("zfs", &ours.0, props), get("zfs", &theirs.0, props));
    assert_eq!(get("zfs", &ours.0, "compression"), ["compression\tgzip\treceived"]);
}

#[test]
fn mount_flags_follow_exec_setuid_devices_readonly_and_atime() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let fs = Scratch::create(&live, "set-flags", &[]);
    let point = fs.mount_point();
    let mut args = SetResourcePropertiesArgs::new(&fs.0);
    for prop in [ZfsProp::Exec, ZfsProp::Setuid, ZfsProp::Devices, ZfsProp::Atime] {
        args.set(prop, "off").unwrap();
    }
    args.set(ZfsProp::Readonly, "on").unwrap();
    live.zfs.set_resource_properties(&args).unwrap();
    let off = MountAttr::NOEXEC | MountAttr::NOSUID | MountAttr::NODEV | MountAttr::RDONLY;
    assert_eq!(attrs(&point) & (off | MountAttr::__ATIME), off | MountAttr::NOATIME);
    let mut args = SetResourcePropertiesArgs::new(&fs.0);
    args.set(ZfsProp::Atime, "on")
        .unwrap()
        .set(ZfsProp::Relatime, "off")
        .unwrap();
    live.zfs.set_resource_properties(&args).unwrap();
    for prop in [ZfsProp::Exec, ZfsProp::Readonly] {
        let args = InheritResourcePropertyArgs {
            resource: &fs.0,
            property: prop.name(),
            ..Default::default()
        };
        live.zfs.inherit_resource_property(&args).unwrap();
    }
    let now = attrs(&point);
    assert_eq!(now & off, MountAttr::NOSUID | MountAttr::NODEV);
    assert_eq!(now.bits() & MountAttr::__ATIME.bits(), Atime::Strictatime as u64);
}

#[test]
fn every_mount_of_a_legacy_filesystem_follows_and_only_the_first_mount_of_another() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let legacy = Scratch::create(&live, "set-legacy", &["mountpoint=legacy"]);
    let first = ExtraMount::new(&["-t", "zfs", &legacy.0]);
    let second = ExtraMount::new(&["-t", "zfs", &legacy.0]);
    let fs = Scratch::create(&live, "set-bound", &[]);
    let bind = ExtraMount::new(&["--bind", fs.mount_point().to_str().unwrap()]);
    for resource in [&legacy.0, &fs.0] {
        let mut args = SetResourcePropertiesArgs::new(resource);
        args.set(ZfsProp::Exec, "off").unwrap();
        live.zfs.set_resource_properties(&args).unwrap();
    }
    for dir in [&first.0, &second.0] {
        assert!(attrs(dir).contains(MountAttr::NOEXEC), "{dir}");
    }
    assert!(attrs(fs.mount_point()).contains(MountAttr::NOEXEC));
    assert!(!attrs(&bind.0).contains(MountAttr::NOEXEC));
    drop((bind, second, first));
}

fn scratch_pool(live: &Live, name: &str, bare: bool) -> ScratchPool {
    let (pool, files) = ScratchPool::files(live, name, 1, "128M");
    let vdevs = PoolVdevs {
        storage: vec![VdevSpec::Device(Device::File(&files[0]))],
        ..PoolVdevs::default()
    };
    let mut args = CreatePoolArgs::new(&pool, vdevs);
    args.force = true;
    if bare {
        for feature in features() {
            args.feature(feature.name, false).unwrap();
        }
    }
    ScratchPool::create(live, &mut args)
}

#[test]
fn pool_properties_and_features_are_set_as_zpool_get_shows_them_and_all_or_none() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let pool = scratch_pool(&live, "setprops", true);
    let mut args = SetPoolPropertiesArgs::new(&pool.0);
    args.set(PoolProp::Comment, "spare shelf")
        .unwrap()
        .set(PoolProp::Autotrim, "on")
        .unwrap()
        .set("org.example:shelf", "3")
        .unwrap()
        .enable_feature("async_destroy")
        .unwrap();
    live.zfs.set_pool_properties(&args).unwrap();
    let props = "comment,autotrim,org.example:shelf,feature@async_destroy,feature@empty_bpobj";
    let expected = [
        "comment\tspare shelf\tlocal",
        "autotrim\ton\tlocal",
        "org.example:shelf\t3\tlocal",
        "feature@async_destroy\tenabled\tlocal",
        "feature@empty_bpobj\tdisabled\tlocal",
    ];
    assert_eq!(get("zpool", &pool.0, props), expected);
    let mut args = SetPoolPropertiesArgs::new(&pool.0);
    args.set(PoolProp::Autotrim, "off")
        .unwrap()
        .set(PoolProp::Comment, "x".repeat(33))
        .unwrap();
    assert_eq!(
        live.zfs.set_pool_properties(&args).unwrap_err().errno(),
        Some(Errno::E2BIG)
    );
    assert_eq!(get("zpool", &pool.0, props), expected);
}

#[test]
fn the_setters_are_refused_to_a_user_without_the_permission() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let resource = format!("{}/fs", live.pool);
    let mut args = SetResourcePropertiesArgs::new(&resource);
    args.set("org.example:owner", "mallory")
        .unwrap()
        .set(ZfsProp::Atime, "off")
        .unwrap();
    let err = live.zfs.set_resource_properties(&args).unwrap_err();
    let Error::Ioctl(truenas_rlibzfs::truenas_zfs_ioctl::Error::ItemsFailed { failed, .. }) = &err else {
        panic!("{err:?}");
    };
    let failed: Vec<(&str, Errno)> = failed.iter().map(|(name, errno)| (name.as_str(), *errno)).collect();
    assert_eq!(failed, [("org.example:owner", Errno::EPERM), ("atime", Errno::EPERM)]);
    let inherit = InheritResourcePropertyArgs {
        resource: &resource,
        property: "user:sent",
        ..Default::default()
    };
    assert_eq!(
        live.zfs.inherit_resource_property(&inherit).unwrap_err().errno(),
        Some(Errno::EPERM)
    );
    let mut args = SetPoolPropertiesArgs::new(&live.pool);
    args.set(PoolProp::Comment, "mallory").unwrap();
    assert_eq!(
        live.zfs.set_pool_properties(&args).unwrap_err().errno(),
        Some(Errno::EPERM)
    );
}

#[test]
fn values_zfs_set_refuses_are_refused_and_those_it_takes_are_set_as_it_sets_them() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let ours = Scratch::create(&live, "set-rules", &[]);
    let cli = Scratch::create(&live, "set-rules-cli", &[]);
    let refused: [(&str, &str, NewValue, &str); 6] = [
        (
            "special_small_blocks",
            "16777217",
            NewValue::Number(16_777_217),
            "must be between zero and 16M",
        ),
        (
            "sharenfs",
            "rw,no_such_option",
            "rw,no_such_option".into(),
            "cannot be set to invalid options",
        ),
        ("sharenfs", "", "".into(), "cannot be set to invalid options"),
        (
            "sharesmb",
            "name=share",
            "name=share".into(),
            "cannot be set to invalid options",
        ),
        ("keylocation", "file://key", "file://key".into(), "invalid keylocation"),
        ("mlslabel", "none", "none".into(), "mlslabels are unsupported"),
    ];
    for (property, text, value, words) in refused {
        let said = refused_by("zfs", &["set", &format!("{property}={text}"), &cli.0]);
        assert!(said.contains(words), "zfs set {property}={text}: {said}");
        match SetResourcePropertiesArgs::new(&ours.0).set(property, value) {
            Err(Error::PropertyRefused {
                reason: PropertyRefusal::BadValue(_),
                ..
            }) => {}
            other => panic!("{property}={text}: {other:?}"),
        }
    }
    let taken: [(&str, &str, NewValue); 8] = [
        ("special_small_blocks", "16777216", NewValue::Number(16 << 20)),
        (
            "sharenfs",
            "rw=@10.0.0.0/8,no_root_squash",
            "rw=@10.0.0.0/8,no_root_squash".into(),
        ),
        ("sharenfs", "off", "off".into()),
        ("sharesmb", "off", "off".into()),
        ("keylocation", "none", "none".into()),
        ("quota", "none", "none".into()),
        ("filesystem_limit", "none", "none".into()),
        ("snapshot_limit", "none", "none".into()),
    ];
    for (property, text, value) in taken {
        let mut args = SetResourcePropertiesArgs::new(&ours.0);
        args.set(property, value).unwrap();
        live.zfs.set_resource_properties(&args).unwrap();
        let _ = Command::new("zfs")
            .args(["set", &format!("{property}={text}"), &cli.0])
            .output();
        assert_eq!(
            get("zfs", &ours.0, property),
            get("zfs", &cli.0, property),
            "{property}={text}"
        );
    }
}

#[test]
fn copies_3_on_an_encrypted_resource_is_refused_in_the_words_of_zfs_set() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let key = format!("/var/tmp/{}/set-copies-key", live.pool);
    std::fs::write(&key, format!("{}-copies-passphrase\n", live.pool)).unwrap();
    let location = format!("keylocation=file://{key}");
    let encrypted = Scratch::create_by_cli(
        &live,
        "set-copies",
        &["encryption=on", "keyformat=passphrase", location.as_str()],
    );
    let plain = Scratch::create(&live, "set-copies-plain", &[]);
    let said = refused_by("zfs", &["set", "copies=3", &encrypted.0]);
    let copies = |resource: &str, copies: u64| {
        let mut args = SetResourcePropertiesArgs::new(resource);
        args.set("copies", copies).unwrap();
        live.zfs.set_resource_properties(&args)
    };
    let words = "encrypted datasets cannot have 3 copies";
    match copies(&encrypted.0, 3) {
        Err(e @ Error::PropertyRefused { .. }) => {
            assert!(said.contains(words) && e.to_string().contains(words), "{said} / {e}");
        }
        other => panic!("{other:?}"),
    }
    copies(&encrypted.0, 2).unwrap();
    copies(&plain.0, 3).unwrap();
    assert_eq!(get("zfs", &encrypted.0, "copies"), ["copies\t2\tlocal"]);
    assert_eq!(get("zfs", &plain.0, "copies"), ["copies\t3\tlocal"]);
    let _ = std::fs::remove_file(&key);
}

#[test]
fn a_property_zfs_inherit_refuses_as_not_inherited_is_refused_and_inherit_s_reverts_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let ours = Scratch::create(&live, "set-noinherit", &["quota=1073741824"]);
    let cli = Scratch::create(&live, "set-noinherit-cli", &["quota=1073741824"]);
    let volume = Scratch(format!("{}/set-noinherit-vol", live.pool));
    volume.destroy();
    create_volume(&live, &volume.0, 8 << 20);
    let inherit = |resource: &str, property: &str, source| {
        live.zfs.inherit_resource_property(&InheritResourcePropertyArgs {
            resource,
            property,
            source,
        })
    };
    let said = refused_by("zfs", &["inherit", "quota", &cli.0]);
    assert!(said.contains(&PropertyRefusal::NotInherited.to_string()), "{said}");
    refused_by("zfs", &["inherit", "-S", "volsize", &volume.0]);
    for (resource, property, source) in [
        (&ours.0, "quota", InheritSource::Parent),
        (&volume.0, "volsize", InheritSource::Received),
    ] {
        match inherit(resource, property, source) {
            Err(Error::PropertyRefused {
                reason: PropertyRefusal::NotInherited,
                ..
            }) => {}
            other => panic!("{property}: {other:?}"),
        }
    }
    inherit(&ours.0, "quota", InheritSource::Received).unwrap();
    run("zfs", &["inherit", "-S", "quota", &cli.0]);
    assert_eq!(get("zfs", &ours.0, "quota"), get("zfs", &cli.0, "quota"));
    run("udevadm", &["settle"]);
}

#[test]
fn the_volsize_a_read_only_volume_has_already_does_not_stop_it_being_made_writable() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let volume = Scratch(format!("{}/set-volsize-ro", live.pool));
    volume.destroy();
    let size = 8u64 << 20;
    let mut create = CreateResourceArgs::new(&volume.0, NewResource::Volume { size });
    create.set(ZfsProp::Readonly, "on").unwrap();
    live.zfs.create_resource(&create).unwrap();
    let mut args = SetResourcePropertiesArgs::new(&volume.0);
    args.set(ZfsProp::Volsize, size)
        .unwrap()
        .set(ZfsProp::Readonly, "off")
        .unwrap();
    live.zfs.set_resource_properties(&args).unwrap();
    assert_eq!(
        get("zfs", &volume.0, "volsize,readonly"),
        ["volsize\t8388608\tlocal", "readonly\toff\tlocal"]
    );
    run("udevadm", &["settle"]);
}

#[test]
fn pool_values_zpool_set_refuses_are_refused_and_those_it_takes_are_set_as_it_sets_them() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let pool = scratch_pool(&live, "setrules", false);
    let work = format!("/var/tmp/{}", live.pool);
    let local = format!("{work}/setrules-local");
    std::fs::write(&local, "async_destroy\nfrom_a_newer_zfs\n").unwrap();
    let boot = format!("{}/boot", pool.0);
    create_filesystem(&live, &boot, &[], true);
    let other_pool = format!("{}x/boot", pool.0);
    let refused: [(&str, &str, NewValue, &str); 9] = [
        (
            "ashift",
            "8",
            NewValue::Number(8),
            "only values between 9 and 16 are allowed",
        ),
        (
            "ashift",
            "17",
            NewValue::Number(17),
            "only values between 9 and 16 are allowed",
        ),
        ("bootfs", &live.pool, live.pool.as_str().into(), "is an invalid name"),
        ("bootfs", &other_pool, other_pool.as_str().into(), "is an invalid name"),
        (
            "compatibility",
            "rlibzfs-no-such-file",
            "rlibzfs-no-such-file".into(),
            "could not read/parse",
        ),
        (
            "compatibility",
            ",",
            ",".into(),
            "no valid compatibility files specified",
        ),
        (
            "compatibility",
            &local,
            local.as_str().into(),
            "invalid feature name(s) in local compatibility files",
        ),
        (
            "cachefile",
            "/nonexistent-rlibzfs/zpool.cache",
            "/nonexistent-rlibzfs/zpool.cache".into(),
            "is not a valid directory",
        ),
        (
            "cachefile",
            "zpool.cache",
            "zpool.cache".into(),
            "must be empty, an absolute path, or 'none'",
        ),
    ];
    for (property, text, value, words) in refused {
        let said = refused_by("zpool", &["set", &format!("{property}={text}"), &pool.0]);
        assert!(said.contains(words), "zpool set {property}={text}: {said}");
        let mut args = SetPoolPropertiesArgs::new(&pool.0);
        match args
            .set(property, value)
            .and_then(|args| live.zfs.set_pool_properties(args))
        {
            Err(Error::PropertyRefused {
                reason: PropertyRefusal::BadValue(_),
                ..
            }) => {}
            other => panic!("{property}={text}: {other:?}"),
        }
    }
    let cache = format!("{work}/setrules.cache");
    let taken: [(&str, &str, NewValue); 8] = [
        ("ashift", "12", NewValue::Number(12)),
        ("ashift", "0", NewValue::Number(0)),
        ("bootfs", &boot, boot.as_str().into()),
        ("bootfs", "", "".into()),
        ("compatibility", "compat-2021", "compat-2021".into()),
        ("compatibility", "off", "off".into()),
        ("cachefile", &cache, cache.as_str().into()),
        ("cachefile", "none", "none".into()),
    ];
    for (property, text, value) in taken {
        let mut args = SetPoolPropertiesArgs::new(&pool.0);
        args.set(property, value).unwrap();
        live.zfs.set_pool_properties(&args).unwrap();
        let ours = get("zpool", &pool.0, property);
        run("zpool", &["set", &format!("{property}={text}"), &pool.0]);
        assert_eq!(ours, get("zpool", &pool.0, property), "{property}={text}");
    }
    let _ = std::fs::remove_file(&local);
    let _ = std::fs::remove_file(&cache);
}
