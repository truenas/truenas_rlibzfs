// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_zfs_ioctl::Ioc;
use truenas_zfs_ioctl::testing::{list_of, name, put_nvlist, text};

use super::*;
use crate::Altroot;
use crate::resource::NameError;

const OWN: u64 = 0x11;
const OTHER: u64 = 0x22;

type Call = (Ioc, String, u64, u64, Option<NvList>, Option<NvList>, Option<String>);

fn kernel(result: Result<(), Errno>) -> (Zfs, Arc<Mutex<Vec<Call>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&log);
    let zfs = Zfs::fake_logging(Some("p: "), move |ioc, cmd, src, dst| {
        let conf = usize::try_from(cmd.zc_nvlist_conf_size).unwrap();
        let list = |bytes: &[u8]| (!bytes.is_empty()).then(|| NvList::unpack(bytes).unwrap());
        let (config, props, history) = match ioc {
            Ioc::PoolImport => (list(&src[..conf]), list(&src[conf..]), None),
            Ioc::PoolExport => (None, None, src.strip_suffix(b"\0").map(<[u8]>::to_vec)),
            Ioc::LogHistory => {
                let message = NvList::unpack(src).unwrap();
                let line = message.lookup::<&str>("message").unwrap().to_owned();
                (None, None, Some(line.into_bytes()))
            }
            _ => panic!("unexpected {ioc}"),
        };
        let history = history.map(|line| String::from_utf8(line).unwrap());
        let call = (ioc, name(cmd), cmd.zc_guid, cmd.zc_cookie, config, props, history);
        seen.lock().unwrap().push(call);
        match ioc {
            Ioc::PoolImport => {
                put_nvlist(cmd, dst, &list_of(&[("load_info", NvList::new().into())]))?;
                result
            }
            Ioc::PoolExport => result,
            _ => put_nvlist(cmd, dst, &NvList::new()),
        }
    });
    (zfs, log)
}

fn importable(more: &[(&str, NvValue)]) -> ImportablePool {
    let mut stats = vec![0u64; 48];
    stats[1] = 7;
    let root = list_of(&[("type", text("root")), ("vdev_stats", stats.into())]);
    let mut raw = list_of(&[
        ("name", text("tank")),
        ("pool_guid", 7u64.into()),
        ("version", 28u64.into()),
        ("state", 1u64.into()),
        ("vdev_tree", root.into()),
    ]);
    for (name, value) in more {
        raw.add(name, value.clone()).unwrap();
    }
    ImportablePool::new(raw, OWN, None).unwrap()
}

fn reason(result: Result<(), Error>) -> ImportError {
    match result {
        Err(Error::Import { pool, reason }) => {
            assert_eq!(pool, "tank");
            reason
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_import_sends_the_configuration_found_and_logs_the_name_the_pool_had_unless_it_is_read_only() {
    let (zfs, log) = kernel(Ok(()));
    let pool = importable(&[("only", text("the kernel knows"))]);
    let mut args = ImportPoolArgs::new(&pool);
    zfs.import_pool_on(OWN, &args).unwrap();
    args.name = ImportName::New("lake");
    args.allow_missing_log = true;
    args.set("comment", "x")
        .unwrap()
        .enable_feature("lz4_compress")
        .unwrap();
    zfs.import_pool_on(OWN, &args).unwrap();
    let mut args = ImportPoolArgs::new(&pool);
    args.name = ImportName::Temporary("lake");
    args.set("readonly", true).unwrap().set("altroot", "/mnt").unwrap();
    zfs.import_pool_on(OWN, &args).unwrap();
    let import = |name: &str, flags, props| {
        let config = Some(pool.raw.clone());
        (Ioc::PoolImport, name.to_owned(), 7, flags, config, props, None)
    };
    let logged = || {
        let line = Some("p: zpool import tank".to_owned());
        (Ioc::LogHistory, String::new(), 0, 0, None, None, line)
    };
    let set = list_of(&[("comment", text("x")), ("feature@lz4_compress", 0u64.into())]);
    let read_only = list_of(&[("readonly", 1u64.into()), ("altroot", text("/mnt"))]);
    assert_eq!(
        *log.lock().unwrap(),
        [
            import("tank", 0, None),
            logged(),
            import("lake", 0x4, Some(set)),
            logged(),
            import("lake", 0x10, Some(read_only)),
        ]
    );
}

#[test]
fn a_pool_another_host_may_have_is_refused_before_it_is_sent_unless_forced() {
    let host = |hostid: u64| ("hostid", NvValue::from(hostid));
    let state = |state: u64| ("state", NvValue::from(state));
    let info = |pairs: &[(&str, NvValue)]| ("load_info", NvValue::Nvlist(list_of(pairs)));
    let mmp = |state: u64| ("mmp_state", NvValue::from(state));
    let other = |hostid, hostname: Option<&str>, timestamp| ImportError::OtherHost {
        hostid,
        hostname: hostname.map(str::to_owned),
        timestamp,
    };
    let refused = [
        (
            vec![
                state(0),
                host(OTHER),
                ("hostname", text("nas")),
                ("timestamp", 5u64.into()),
            ],
            other(OTHER, Some("nas"), Some(5)),
        ),
        (vec![state(2), host(OTHER)], other(OTHER, None, None)),
        (vec![state(0)], other(0, None, None)),
        (
            vec![state(0), host(OWN), info(&[host(OTHER), ("hostname", text("old"))])],
            other(OTHER, Some("old"), None),
        ),
        (
            vec![
                state(0),
                host(OTHER),
                info(&[mmp(0), ("mmp_hostid", 5u64.into()), ("mmp_hostname", text("active"))]),
            ],
            ImportError::ActiveOnHost {
                hostid: 5,
                hostname: Some("active".to_owned()),
            },
        ),
        (vec![state(1), info(&[mmp(2)])], ImportError::NoHostid),
        (vec![state(0), host(OTHER), info(&[mmp(1)])], other(OTHER, None, None)),
    ];
    for (config, why) in &refused {
        let (zfs, log) = kernel(Ok(()));
        let pool = importable(config);
        let mut args = ImportPoolArgs::new(&pool);
        assert_eq!(reason(zfs.import_pool_on(OWN, &args)), *why, "{config:?}");
        assert_eq!(log.lock().unwrap().len(), 0);
        args.force = true;
        zfs.import_pool_on(OWN, &args).unwrap();
        assert_eq!(log.lock().unwrap().len(), 2);
    }
    let taken = [
        vec![state(0), host(OWN)],
        vec![state(1), host(OTHER)],
        vec![state(1), host(OTHER), info(&[mmp(1)])],
        vec![state(0), host(OTHER), info(&[host(OWN)])],
    ];
    for config in &taken {
        let (zfs, _) = kernel(Ok(()));
        let pool = importable(config);
        zfs.import_pool_on(OWN, &ImportPoolArgs::new(&pool)).unwrap();
    }
}

#[test]
fn a_version_that_zfs_never_had_is_refused_even_when_forced() {
    let (zfs, log) = kernel(Ok(()));
    for (version, known) in [
        (0, false),
        (1, true),
        (28, true),
        (29, false),
        (4999, false),
        (5000, true),
        (5001, false),
    ] {
        let pool = importable(&[("version", NvValue::from(version))]);
        let mut args = ImportPoolArgs::new(&pool);
        args.force = true;
        match known {
            true => zfs.import_pool_on(OWN, &args).unwrap(),
            false => assert_eq!(
                reason(zfs.import_pool_on(OWN, &args)),
                ImportError::UnsupportedVersion(version)
            ),
        }
    }
    assert_eq!(log.lock().unwrap().len(), 6);
}

#[test]
fn what_the_kernel_would_refuse_only_once_the_pool_is_loaded_or_pass_over_is_refused_before() {
    let (zfs, log) = kernel(Ok(()));
    let pool = importable(&[("version", 10u64.into())]);
    let set = |name: &str, value: NewValue| match ImportPoolArgs::new(&pool).set(name, value) {
        Ok(_) => None,
        Err(Error::PropertyRefused { reason, .. }) => Some(reason),
        Err(other) => panic!("{other:?}"),
    };
    let number = NewValue::Number;
    let long = "c".repeat(33);
    for (name, value, taken) in [
        ("altroot", "/mnt".into(), true),
        ("altroot", "mnt".into(), false),
        ("bootfs", "tank/fs".into(), false),
        ("bootfs", "".into(), false),
        ("version", number(9), false),
        ("version", number(10), true),
        ("version", number(28), true),
        ("version", number(29), false),
        ("version", number(5000), false),
        ("comment", long[1..].into(), true),
        ("comment", long.as_str().into(), false),
        ("comment", "a\nb".into(), false),
        ("ashift", number(8), false),
        ("ashift", number(12), true),
        ("readonly", true.into(), true),
        ("size", number(1), false),
        ("org.example:shelf", "a".into(), true),
        ("no_such_property", "a".into(), false),
    ] {
        assert_eq!(set(name, value.clone()).is_none(), taken, "{name} {value:?}");
    }
    let refused = |hostid: u64, give: &dyn Fn(&mut ImportPoolArgs<'_>)| {
        let mut args = ImportPoolArgs::new(&pool);
        give(&mut args);
        match zfs.import_pool_on(hostid, &args) {
            Err(Error::PropertyRefused { property, .. }) => property,
            other => panic!("{other:?}"),
        }
    };
    for property in ["comment", "org.example:shelf", "feature@lz4_compress"] {
        let read_only = |args: &mut ImportPoolArgs<'_>| {
            args.set("readonly", true).unwrap().set("cachefile", "none").unwrap();
            match property.strip_prefix("feature@") {
                Some(feature) => args.enable_feature(feature),
                None => args.set(property, "x"),
            }
            .unwrap();
        };
        assert_eq!(refused(OWN, &read_only), property);
    }
    let give = |property: &'static str, value: NewValue| {
        move |args: &mut ImportPoolArgs<'_>| {
            args.set(property, value.clone()).unwrap();
        }
    };
    for value in [true, false] {
        assert_eq!(refused(0, &give("multihost", value.into())), "multihost");
    }
    let cachefile = give("cachefile", "/no/such/directory/file".into());
    assert_eq!(refused(OWN, &cachefile), "cachefile");
    let compatibility = give("compatibility", "no-such-file".into());
    assert_eq!(refused(OWN, &compatibility), "compatibility");
    let versioned = |args: &mut ImportPoolArgs<'_>| {
        args.set("version", 28).unwrap().enable_feature("lz4_compress").unwrap();
    };
    assert_eq!(refused(OWN, &versioned), "feature@lz4_compress");
    for new in [ImportName::New("mirror"), ImportName::Temporary("a/b")] {
        let mut args = ImportPoolArgs::new(&pool);
        args.name = new;
        match zfs.import_pool_on(OWN, &args) {
            Err(Error::PoolRefused {
                pool,
                reason: PoolRefusal::BadName(_),
            }) => assert_eq!(Some(pool.as_str()), new.new_name()),
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(log.lock().unwrap().len(), 0);
    let mut args = ImportPoolArgs::new(&pool);
    args.set("multihost", true).unwrap();
    zfs.import_pool_on(OWN, &args).unwrap();
}

#[test]
fn a_feature_that_the_loaded_module_lacks_is_refused_for_an_import() {
    let (mut zfs, log) = kernel(Ok(()));
    let _module = zfs.support_only("hole_birth");
    let pool = importable(&[]);
    let import = |feature| {
        let mut args = ImportPoolArgs::new(&pool);
        args.enable_feature(feature).unwrap();
        zfs.import_pool_on(OWN, &args)
    };
    import("hole_birth").unwrap();
    let sent = log.lock().unwrap().len();
    let Err(Error::PropertyRefused { property, reason }) = import("zstd_compress") else {
        panic!("imported");
    };
    assert_eq!(
        (property.as_str(), reason),
        ("feature@zstd_compress", PropertyRefusal::Unknown)
    );
    assert_eq!(log.lock().unwrap().len(), sent);
}

#[test]
fn a_failed_import_says_why_from_its_error_and_what_the_kernel_learned() {
    let failed = |errno: Errno, info: Option<&[(&str, NvValue)]>| {
        let config = match info {
            Some(pairs) => list_of(&[("load_info", list_of(pairs).into())]),
            None => NvList::new(),
        };
        let reason = reason(Err(import_failed(
            "tank",
            truenas_zfs_ioctl::Error::ImportFailed { errno, config },
        )));
        assert_eq!(reason.errno(), Some(errno), "{reason:?}");
        reason
    };
    let features = || list_of(&[("org.example:a", text("does a")), ("org.example:b", text(""))]);
    let unsupported = |readonly| ImportError::UnsupportedFeatures {
        features: [("org.example:a", "does a"), ("org.example:b", "")]
            .map(|(guid, what)| (guid.to_owned(), what.to_owned()))
            .into(),
        readonly,
    };
    let unsup = || ("unsup_feat", NvValue::Nvlist(features()));
    assert_eq!(failed(Errno::ENOTSUP, Some(&[unsup()])), unsupported(false));
    let readonly = [unsup(), ("can_rdonly", NvValue::Boolean)];
    assert_eq!(failed(Errno::ENOTSUP, Some(&readonly)), unsupported(true));

    let active = ("mmp_state", NvValue::Uint64(0));
    let result = |errno: Errno| ("mmp_result", NvValue::Uint32(errno.0 as u32));
    let mmp = |pairs: &[(&str, NvValue)]| failed(Errno::EREMOTEIO, Some(pairs));
    assert_eq!(
        mmp(&[active.clone(), result(Errno::ENODEV)]),
        ImportError::ClaimDeviceMissing
    );
    assert_eq!(
        mmp(&[active.clone(), result(Errno::EIO)]),
        ImportError::ClaimWriteFailed
    );
    let host = [("mmp_hostid", 9u64.into()), ("mmp_hostname", text("nas"))];
    assert_eq!(
        mmp(&[&[active, result(Errno::EREMOTEIO)], &host[..]].concat()),
        ImportError::ActiveOnHost {
            hostid: 9,
            hostname: Some("nas".to_owned())
        }
    );
    assert_eq!(
        mmp(&[("mmp_state", 2u64.into()), result(Errno::ENXIO)]),
        ImportError::NoHostid
    );

    let leaf = |guid: u64| list_of(&[("type", text("file")), ("guid", guid.into())]);
    let mirror = list_of(&[
        ("type", text("mirror")),
        ("guid", 3u64.into()),
        ("children", vec![leaf(4), leaf(5)].into()),
    ]);
    let missing = list_of(&[("children", vec![mirror, leaf(6)].into())]);
    let ImportError::MissingLog(vdevs) = failed(Errno::ENXIO, Some(&[("missing_vdevs", missing.into())])) else {
        panic!()
    };
    let guids: Vec<u64> = vdevs.iter().flat_map(Vdev::iter).map(|vdev| vdev.guid).collect();
    assert_eq!(guids, [3, 4, 5, 6]);

    for (errno, why) in [
        (Errno::EEXIST, ImportError::Exists),
        (Errno::EROFS, ImportError::ReadOnlyDevice),
        (Errno::EBUSY, ImportError::DeviceInUse),
        (Errno::ENAMETOOLONG, ImportError::NameTooLong),
        (Errno::EINVAL, ImportError::BadConfig),
    ] {
        assert_eq!(failed(errno, Some(&[])), why);
    }
    let rewind = [("rewind_info", NvValue::Nvlist(NvList::new()))];
    for errno in [Errno::EIO, Errno::ENXIO, Errno::ENOTSUP, Errno::EREMOTEIO] {
        for (info, kept) in [(Some(&rewind[..]), Some(list_of(&rewind))), (None, None)] {
            let load_info = kept.clone();
            assert_eq!(failed(errno, info), ImportError::Failed { errno, load_info });
        }
    }
}

#[test]
fn an_error_that_is_not_the_pool_s_keeps_its_ioctl() {
    let (zfs, log) = kernel(Err(Errno::EPERM));
    let pool = importable(&[]);
    let refused = zfs.import_pool_on(OWN, &ImportPoolArgs::new(&pool));
    assert_eq!(refused.unwrap_err().errno(), Some(Errno::EPERM));
    assert_eq!(log.lock().unwrap().len(), 1);
    let other = truenas_zfs_ioctl::Error::Unsupported(Ioc::PoolImport);
    assert!(matches!(import_failed("tank", other), Error::Ioctl(_)));
}

#[test]
fn an_export_logs_whether_it_was_forced_before_the_pool_goes_and_nothing_of_its_own() {
    let (zfs, log) = kernel(Ok(()));
    for force in [false, true] {
        zfs.export_pool(&ExportPoolArgs {
            name: "mirror1",
            force,
            ..ExportPoolArgs::default()
        })
        .unwrap();
    }
    let export = |forced, line: &str| {
        let line = Some(line.to_owned());
        (Ioc::PoolExport, "mirror1".to_owned(), 0, forced, None, None, line)
    };
    assert_eq!(
        *log.lock().unwrap(),
        [export(0, "p: zpool export"), export(1, "p: zpool export -f")]
    );
    let args = ExportPoolArgs {
        name: "gone",
        ..ExportPoolArgs::default()
    };
    let (zfs, _) = kernel(Err(Errno::ENOENT));
    assert!(matches!(zfs.export_pool(&args), Err(Error::NoSuchPool(name)) if name == "gone"));
    let (zfs, _) = kernel(Err(Errno::EXDEV));
    assert_eq!(zfs.export_pool(&args).unwrap_err().errno(), Some(Errno::EXDEV));
    match zfs.export_pool(&ExportPoolArgs {
        name: "tank/fs",
        ..ExportPoolArgs::default()
    }) {
        Err(Error::PoolRefused { reason, .. }) => {
            assert!(matches!(reason, PoolRefusal::BadName(NameError::InvalidChar('/'))))
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_pool_imported_again_read_only_is_read_with_the_altroot_it_has_now() {
    let root = Arc::new(Mutex::new("/old"));
    let now = Arc::clone(&root);
    let zfs = Zfs::fake(move |ioc, cmd, _, dst| match ioc {
        Ioc::PoolConfigs if cmd.zc_cookie == 1 => Err(Errno::EEXIST),
        Ioc::PoolConfigs => {
            cmd.zc_cookie = 1;
            put_nvlist(cmd, dst, &NvList::new())
        }
        Ioc::PoolGetProps => {
            let altroot = list_of(&[("value", text(*now.lock().unwrap()))]);
            put_nvlist(cmd, dst, &list_of(&[("altroot", altroot.into())]))
        }
        Ioc::PoolImport => put_nvlist(cmd, dst, &NvList::new()),
        _ => panic!("unexpected {ioc}"),
    });
    let altroot = || zfs.altroot("tank", Altroot::Cached).unwrap();
    assert_eq!(altroot().as_deref(), Some("/old"));
    *root.lock().unwrap() = "/new";
    assert_eq!(altroot().as_deref(), Some("/old"));
    let pool = importable(&[]);
    let mut args = ImportPoolArgs::new(&pool);
    args.set("readonly", true).unwrap();
    zfs.import_pool_on(OWN, &args).unwrap();
    assert_eq!(altroot().as_deref(), Some("/new"));
}
