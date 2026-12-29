// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use truenas_nvpair::NvList;
use truenas_ros::secrets::Secret;
use truenas_zfs_ioctl::testing::{name, put_nvlist, secret_memory};

use super::*;
use crate::resource::encryption::KeyRefusal;
use crate::resource::encryption::material::tests::{KeyFile, PASSPHRASE, hex, reason};
use crate::resource::name::NameError;
use crate::resource::set::tests::{ENCRYPTED, LARGEST, pool_props, refusal, resource_props};
use crate::resource::{DMU_OST_ZFS, DMU_OST_ZVOL};
pub(crate) use crate::snapshot::model::config;

const GIB: u64 = 1 << 30;

type Log = Arc<Mutex<Vec<(Ioc, String, NvList)>>>;

fn kernel(resources: &[(&str, u32)], top_level: Vec<NvList>, refuse: Option<Errno>) -> (Zfs, Log) {
    let log = Log::default();
    let seen = Arc::clone(&log);
    let names: Mutex<HashMap<String, u32>> =
        Mutex::new(resources.iter().map(|&(name, kind)| (name.to_owned(), kind)).collect());
    let zfs = Zfs::fake_logging(Some("p: "), move |ioc, cmd, src, dst| {
        let sent = if src.is_empty() {
            NvList::new()
        } else {
            NvList::unpack(src).unwrap()
        };
        let resource = name(cmd);
        seen.lock().unwrap().push((ioc, resource.clone(), sent.clone()));
        match ioc {
            Ioc::ObjsetStats => {
                let kind = *names.lock().unwrap().get(&resource).ok_or(Errno::ENOENT)?;
                cmd.zc_objset_stats.dds_type = kind;
                if cmd.zc_simple == 0 {
                    put_nvlist(cmd, dst, &resource_props(&resource))?;
                }
                Ok(())
            }
            Ioc::Create => {
                if let Some(errno) = refuse {
                    return Err(errno);
                }
                let kind = if sent.lookup::<i32>("type").unwrap() == 3 {
                    DMU_OST_ZVOL
                } else {
                    DMU_OST_ZFS
                };
                names.lock().unwrap().insert(resource, kind);
                put_nvlist(cmd, dst, &NvList::new())
            }
            Ioc::PoolStats => put_nvlist(cmd, dst, &config(top_level.clone())),
            Ioc::PoolGetProps => match names.lock().unwrap().contains_key(&resource) {
                true => put_nvlist(cmd, dst, &pool_props()),
                false => Err(Errno::ENOENT),
            },
            Ioc::LogHistory => put_nvlist(cmd, dst, &NvList::new()),
            _ => Ok(()),
        }
    });
    (zfs, log)
}

pub(crate) fn raidz(parity: u64, ashift: u64, disks: u64) -> NvList {
    let mut vdev = NvList::new();
    vdev.push_string("type", "raidz").unwrap();
    vdev.push("nparity", parity).unwrap();
    vdev.push("ashift", ashift).unwrap();
    let leaves: Vec<NvList> = (0..disks)
        .map(|guid| {
            let mut leaf = NvList::new();
            leaf.push_string("type", "file").unwrap();
            leaf.push("guid", guid + 10).unwrap();
            leaf
        })
        .collect();
    vdev.push("children", leaves).unwrap();
    vdev
}

fn sent(log: &Log, ioc: Ioc) -> Vec<(String, NvList)> {
    log.lock()
        .unwrap()
        .iter()
        .filter(|(i, _, _)| *i == ioc)
        .map(|(_, name, list)| (name.clone(), list.clone()))
        .collect()
}

fn created(log: &Log) -> Vec<(String, NvList)> {
    sent(log, Ioc::Create)
}

fn logged(log: &Log) -> Vec<String> {
    sent(log, Ioc::LogHistory)
        .into_iter()
        .map(|(_, list)| list.lookup::<&str>("message").unwrap().to_owned())
        .collect()
}

fn props(create: &NvList) -> NvList {
    create.lookup::<&NvList>("props").cloned().unwrap_or_default()
}

fn names(list: &NvList) -> Vec<&str> {
    list.iter().filter_map(|pair| pair.name_str()).collect()
}

fn index(prop: ZfsProp, value: &str) -> u64 {
    prop.desc().index_value(value).unwrap()
}

fn resource_refusal(result: Result<(), Error>) -> (ResourceRefusal, Option<Errno>) {
    match result {
        Err(e @ Error::ResourceRefused { .. }) => {
            let errno = e.errno();
            let Error::ResourceRefused { reason, .. } = e else {
                unreachable!()
            };
            (reason, errno)
        }
        other => panic!("{other:?}"),
    }
}

fn vdev(vdev_type: &str, parity: u64, ashift: u64, disks: usize, data: Option<u64>) -> Vdev {
    let parity_kind = matches!(vdev_type, "raidz" | "draid");
    Vdev {
        vdev_type: vdev_type.to_owned(),
        nparity: parity_kind.then_some(parity),
        ashift: Some(ashift),
        draid_ndata: data,
        children: vec![Vdev::default(); disks],
        ..Vdev::default()
    }
}

#[test]
fn auto_reservation_is_what_libzfs_works_out_for_each_layout_and_wraps_where_its_arithmetic_does() {
    let disk = || vdev("disk", 0, 0, 0, None);
    let mirror = || vdev("mirror", 0, 12, 2, None);
    let raidz1 = || vdev("raidz", 1, 12, 3, None);
    let raidz2 = || vdev("raidz", 2, 12, 6, None);
    let cases = [
        (vec![disk()], GIB, 16384, 1_092_616_192),
        (vec![mirror()], 10 * GIB, 8192, 11_075_584_000),
        (vec![raidz1()], 10 * GIB, 16384, 10_907_287_552),
        (vec![raidz1()], 10 * GIB, 131_072, 10_760_486_912),
        (vec![raidz2()], 1 << 40, 8192, 2_233_418_645_504),
        (vec![vdev("raidz", 3, 13, 11, None)], 3 * GIB, 65536, 3_235_905_536),
        (
            vec![mirror(), vdev("raidz", 1, 9, 5, None)],
            7 * GIB,
            4096,
            7_988_576_256,
        ),
        (vec![raidz1(), raidz2()], 5 * GIB, 16384, 5_454_692_352),
        (vec![vdev("draid", 2, 12, 0, Some(4))], 10 * GIB, 16384, 10_907_287_552),
        (vec![vdev("draid", 1, 12, 0, Some(8))], GIB, 512, 69_258_969_088),
        (vec![raidz1()], 1 << 63, 512, 13_839_566_057_257_304_064),
        (vec![disk()], (1 << 63) + (1 << 62), 512, 2_312_605_012_175_355_904),
        (vec![raidz1()], 16384, 16384, 1_851_392),
        (
            vec![vdev("raidz", 2, 0, 3, None)],
            1 << 63,
            1 << 63,
            3_074_457_345_620_093_440,
        ),
        (
            vec![vdev("draid", 2, 0, 0, Some(1))],
            1 << 63,
            1 << 63,
            3_074_457_345_620_093_440,
        ),
    ];
    for (top_level, size, block, expected) in cases {
        assert_eq!(auto_reservation(&top_level, size, block), expected, "{size} in {block}");
    }
}

#[test]
fn a_vdev_whose_numbers_would_have_libzfs_divide_by_zero_is_passed_over_rather_than_panicking() {
    let none = auto_reservation(&[], GIB, 16384);
    for vdev in [
        vdev("raidz", 1, 63, 3, None),
        vdev("raidz", 3, 12, 3, None),
        vdev("raidz", u64::MAX, 12, 3, None),
        vdev("draid", 1, 12, 0, Some(0)),
        vdev("draid", 1, 52, 0, Some(1 << 12)),
        vdev("draid", 1, 12, 0, Some(u64::MAX)),
    ] {
        assert_eq!(
            auto_reservation(std::slice::from_ref(&vdev), GIB, 16384),
            none,
            "{vdev:?}"
        );
    }
}

#[test]
fn a_filesystem_is_created_with_its_properties_and_logged_as_pylibzfs_words_it_unless_the_kernel_fails_it() {
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    let mut args = CreateResourceArgs::new("tank/fs", NewResource::Filesystem);
    args.set("compression", "lz4")
        .unwrap()
        .set("user:note", "a \"b\"")
        .unwrap();
    zfs.create_resource(&args).unwrap();
    zfs.create_resource(&CreateResourceArgs::new("tank/bare", NewResource::Filesystem))
        .unwrap();
    let creates = created(&log);
    assert_eq!(creates[0].0, "tank/fs");
    assert_eq!(creates[0].1.lookup::<i32>("type").unwrap(), 2);
    let props = props(&creates[0].1);
    assert_eq!(names(&props), ["compression", "user:note"]);
    assert_eq!(
        props.lookup::<u64>("compression").unwrap(),
        index(ZfsProp::Compression, "lz4")
    );
    assert!(!creates[1].1.contains("props") && !creates[0].1.contains("hidden_args"));
    assert_eq!(
        logged(&log),
        [
            r#"p: zfs create tank/fs with properties: {"compression":"lz4","user:note":"a \"b\""}"#,
            "p: zfs create tank/bare",
        ]
    );
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], Some(Errno::EPERM));
    let failed = zfs.create_resource(&CreateResourceArgs::new("tank/fs", NewResource::Filesystem));
    assert_eq!(failed.unwrap_err().errno(), Some(Errno::EPERM));
    assert!(logged(&log).is_empty());
}

#[test]
fn the_create_rules_take_creation_only_properties_and_refuse_read_only_ones_and_those_other_fields_give() {
    let mut args = CreateResourceArgs::new("tank/fs", NewResource::Filesystem);
    args.set("casesensitivity", "mixed").unwrap();
    args.set("encryption", "aes-128-gcm").unwrap();
    for (property, reason) in [
        ("used", PropertyRefusal::Readonly),
        ("volsize", PropertyRefusal::GivenByArgs),
        ("keyformat", PropertyRefusal::GivenByArgs),
        ("keylocation", PropertyRefusal::GivenByArgs),
        ("pbkdf2iters", PropertyRefusal::GivenByArgs),
        ("pbkdf2salt", PropertyRefusal::Unknown),
    ] {
        assert_eq!(refusal(args.set(property, 1)), reason, "{property}");
    }
    let mut volume = CreateResourceArgs::new("tank/vol", NewResource::Volume { size: GIB });
    assert_eq!(
        refusal(volume.set("volblocksize", 3000)),
        PropertyRefusal::BadValue("must be a power of two of at least 512")
    );
    volume.set("recordsize", 131_072).unwrap();
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    assert_eq!(
        refusal(zfs.create_resource(&volume)),
        PropertyRefusal::NotFor(ZfsType::Volume)
    );
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn a_volume_sends_its_size_and_is_refused_one_that_is_zero_or_not_a_multiple_of_its_block_size() {
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    let mut args = CreateResourceArgs::new("tank/vol", NewResource::Volume { size: GIB + 8192 });
    args.set("volblocksize", 8192).unwrap();
    zfs.create_resource(&args).unwrap();
    let (name, create) = created(&log).remove(0);
    assert_eq!(name, "tank/vol");
    assert_eq!(create.lookup::<i32>("type").unwrap(), 3);
    let props = props(&create);
    assert_eq!(names(&props), ["volsize", "volblocksize"]);
    assert_eq!(props.lookup::<u64>("volsize").unwrap(), GIB + 8192);
    assert_eq!(
        logged(&log),
        [r#"p: zfs create tank/vol with properties: {"volsize":"1073750016","volblocksize":"8192"}"#]
    );
    for (size, rule) in [
        (0, "cannot be zero"),
        (GIB + 8192, "must be a multiple of volblocksize"),
    ] {
        let args = CreateResourceArgs::new("tank/vol2", NewResource::Volume { size });
        assert_eq!(refusal(zfs.create_resource(&args)), PropertyRefusal::BadValue(rule));
    }
    assert_eq!(created(&log).len(), 1);
}

#[test]
fn refreservation_auto_is_worked_out_from_the_pools_vdevs_and_refused_for_a_filesystem() {
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![raidz(1, 12, 3)], None);
    let mut args = CreateResourceArgs::new("tank/vol", NewResource::Volume { size: 10 * GIB });
    args.set("refreservation", "auto").unwrap();
    zfs.create_resource(&args).unwrap();
    let props = props(&created(&log)[0].1);
    assert_eq!(props.lookup::<u64>("refreservation").unwrap(), 10_907_287_552);
    assert_eq!(
        logged(&log),
        [r#"p: zfs create tank/vol with properties: {"volsize":"10737418240","refreservation":"auto"}"#]
    );
    let mut args = CreateResourceArgs::new("tank/fs", NewResource::Filesystem);
    args.set("refreservation", "auto").unwrap();
    assert_eq!(
        refusal(zfs.create_resource(&args)),
        PropertyRefusal::BadValue("can be auto only for a volume")
    );
    assert_eq!(created(&log).len(), 1);
}

#[test]
fn normalization_turns_utf8only_on_and_utf8only_off_turns_normalization_off_unless_set_as_libzfs_does() {
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    let mut args = CreateResourceArgs::new("tank/norm", NewResource::Filesystem);
    args.set("normalization", "formD").unwrap();
    zfs.create_resource(&args).unwrap();
    let mut args = CreateResourceArgs::new("tank/bytes", NewResource::Filesystem);
    args.set("utf8only", "off").unwrap();
    zfs.create_resource(&args).unwrap();
    let creates = created(&log);
    let norm = props(&creates[0].1);
    assert_eq!(names(&norm), ["normalization", "utf8only"]);
    assert_eq!(norm.lookup::<u64>("utf8only").unwrap(), 1);
    let bytes = props(&creates[1].1);
    assert_eq!(names(&bytes), ["utf8only", "normalization"]);
    assert_eq!(bytes.lookup::<u64>("normalization").unwrap(), 0);
    assert_eq!(
        logged(&log),
        [
            r#"p: zfs create tank/norm with properties: {"normalization":"formD"}"#,
            r#"p: zfs create tank/bytes with properties: {"utf8only":"off"}"#,
        ]
    );
    let mut args = CreateResourceArgs::new("tank/both", NewResource::Filesystem);
    args.set("normalization", "formC")
        .unwrap()
        .set("utf8only", "off")
        .unwrap();
    assert_eq!(
        refusal(zfs.create_resource(&args)),
        PropertyRefusal::BadValue("must be on when normalization is not none")
    );
    assert_eq!(created(&log).len(), 2);
}

#[test]
fn a_pool_name_a_missing_parent_or_pool_a_volume_parent_and_a_taken_name_are_refused_before_any_create() {
    let resources = [
        ("tank", DMU_OST_ZFS),
        ("tank/vol", DMU_OST_ZVOL),
        ("tank/fs", DMU_OST_ZFS),
    ];
    let (zfs, log) = kernel(&resources, vec![], None);
    let create = |name| zfs.create_resource(&CreateResourceArgs::new(name, NewResource::Filesystem));
    assert_eq!(resource_refusal(create("tank")), (ResourceRefusal::IsPool, None));
    assert_eq!(
        resource_refusal(create("tank/gone/fs")),
        (ResourceRefusal::NoParent("tank/gone".into()), Some(Errno::ENOENT))
    );
    assert_eq!(
        resource_refusal(create("tank/vol/fs")),
        (ResourceRefusal::ParentNotFilesystem("tank/vol".into()), None)
    );
    assert_eq!(
        resource_refusal(create("tank/fs")),
        (ResourceRefusal::Exists, Some(Errno::EEXIST))
    );
    assert!(matches!(create("nopool/fs"), Err(Error::NoSuchPool(pool)) if pool == "nopool"));
    assert!(created(&log).is_empty());
}

#[test]
fn a_block_size_larger_than_the_pools_largest_block_is_refused_before_any_create_and_only_one_given_reads_it() {
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    let mut fs = CreateResourceArgs::new("tank/new/fs", NewResource::Filesystem);
    fs.parents = true;
    fs.set("recordsize", 2 * LARGEST).unwrap();
    let mut volume = CreateResourceArgs::new("tank/vol", NewResource::Volume { size: GIB });
    volume.set("volblocksize", 2 * LARGEST).unwrap();
    for (args, block) in [(&fs, "recordsize"), (&volume, "volblocksize")] {
        let result = zfs.create_resource(args);
        assert!(
            matches!(
                &result,
                Err(Error::PropertyRefused {
                    property,
                    reason: PropertyRefusal::BlockTooLarge { largest: LARGEST },
                }) if property == block
            ),
            "{result:?}"
        );
    }
    assert!(created(&log).is_empty());
    let mut elsewhere = CreateResourceArgs::new("nopool/fs", NewResource::Filesystem);
    elsewhere.set("recordsize", LARGEST).unwrap();
    assert!(matches!(zfs.create_resource(&elsewhere), Err(Error::NoSuchPool(pool)) if pool == "nopool"));
    let reads = sent(&log, Ioc::PoolGetProps).len();
    fs.set("recordsize", LARGEST).unwrap();
    volume.set("volblocksize", LARGEST).unwrap();
    for args in [
        &fs,
        &volume,
        &CreateResourceArgs::new("tank/plain", NewResource::Filesystem),
    ] {
        zfs.create_resource(args).unwrap();
    }
    assert_eq!(sent(&log, Ioc::PoolGetProps).len(), reads + 2);
    let names: Vec<String> = created(&log).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["tank/new", "tank/new/fs", "tank/vol", "tank/plain"]);
}

#[test]
fn parents_creates_each_missing_ancestor_shallowest_first_and_takes_a_taken_name_as_done() {
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS), ("tank/vol", DMU_OST_ZVOL)], vec![], None);
    let mut args = CreateResourceArgs::new("tank/a/b/c", NewResource::Filesystem);
    args.parents = true;
    args.set("atime", "off").unwrap();
    zfs.create_resource(&args).unwrap();
    zfs.create_resource(&args).unwrap();
    let creates = created(&log);
    let order: Vec<&str> = creates.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(order, ["tank/a", "tank/a/b", "tank/a/b/c"]);
    assert!(!creates[0].1.contains("props") && !creates[1].1.contains("props"));
    assert_eq!(names(&props(&creates[2].1)), ["atime"]);
    assert_eq!(
        logged(&log),
        [r#"p: zfs create -p tank/a/b/c with properties: {"atime":"off"}"#]
    );
    for (name, refusal) in [
        (
            "tank/vol/x/y",
            Some(ResourceRefusal::ParentNotFilesystem("tank/vol".into())),
        ),
        ("nopool/x", None),
    ] {
        let mut args = CreateResourceArgs::new(name, NewResource::Filesystem);
        args.parents = true;
        match (zfs.create_resource(&args), refusal) {
            (Err(Error::ResourceRefused { reason, .. }), Some(refusal)) => assert_eq!(reason, refusal),
            (Err(Error::NoSuchPool(pool)), None) => assert_eq!(pool, "nopool"),
            (other, _) => panic!("{other:?}"),
        }
    }
    assert_eq!(created(&log).len(), 3);
}

#[test]
fn a_new_encryption_root_sends_its_key_and_key_properties_with_encryption_on_and_logs_no_key_given_as_material() {
    if !secret_memory() {
        return;
    }
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    let raw: Vec<u8> = (100..132).collect();
    let secret = Secret::new(&raw).unwrap();
    let mut args = CreateResourceArgs::new("tank/raw", NewResource::Filesystem);
    args.encryption = Some(NewEncryption::new(KeyFormat::Raw, NewKeySource::Key(&secret)));
    zfs.create_resource(&args).unwrap();
    let file = KeyFile::new("create-pass", &[PASSPHRASE, b"\n"].concat());
    let location = file.location();
    let mut args = CreateResourceArgs::new("tank/pass", NewResource::Filesystem);
    args.set("encryption", "aes-128-gcm").unwrap();
    args.encryption = Some(NewEncryption::new(
        KeyFormat::Passphrase,
        NewKeySource::Location(&location),
    ));
    zfs.create_resource(&args).unwrap();
    let creates = created(&log);
    let raw_props = props(&creates[0].1);
    assert_eq!(names(&raw_props), ["encryption", "keyformat", "keylocation"]);
    assert_eq!(
        raw_props.lookup::<u64>("encryption").unwrap(),
        index(ZfsProp::Encryption, "on")
    );
    assert_eq!(raw_props.lookup::<&str>("keylocation").unwrap(), "prompt");
    let hidden: &NvList = creates[0].1.lookup("hidden_args").unwrap();
    assert_eq!(hex(hidden.lookup::<&[u8]>("wkeydata").unwrap()), hex(&raw));
    let pass_props = props(&creates[1].1);
    assert_eq!(
        names(&pass_props),
        ["encryption", "keyformat", "keylocation", "pbkdf2salt", "pbkdf2iters"]
    );
    assert_eq!(
        pass_props.lookup::<u64>("encryption").unwrap(),
        index(ZfsProp::Encryption, "aes-128-gcm")
    );
    assert_eq!(pass_props.lookup::<&str>("keylocation").unwrap(), location);
    assert_ne!(pass_props.lookup::<u64>("pbkdf2salt").unwrap(), 0);
    assert_eq!(
        logged(&log),
        [
            r#"p: zfs create tank/raw with properties: {"keyformat":"raw","encryption":"on"}"#.to_owned(),
            format!(
                "p: zfs create tank/pass with properties: {}{location}{}",
                r#"{"encryption":"aes-128-gcm","keylocation":""#,
                r#"","keyformat":"passphrase","pbkdf2iters":1300000}"#,
            ),
        ]
    );
    let mut args = CreateResourceArgs::new("tank/off", NewResource::Filesystem);
    args.set("encryption", "off").unwrap();
    args.encryption = Some(NewEncryption::new(KeyFormat::Raw, NewKeySource::Key(&secret)));
    assert_eq!(
        refusal(zfs.create_resource(&args)),
        PropertyRefusal::BadValue("must be on for a new encryption root")
    );
    assert_eq!(created(&log).len(), 2);
}

#[test]
fn a_name_libzfs_would_not_give_a_new_resource_is_refused_before_any_ioctl() {
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    let deep = format!("tank{}", "/d".repeat(50));
    let cases = [
        ("tank/a$b", NameError::InvalidChar('$')),
        ("tank/%new", NameError::ReservedPercent),
        ("tank/fs@snap", NameError::UnexpectedSnapshotDelimiter),
        ("tank/fs#mark", NameError::UnexpectedBookmarkDelimiter),
        ("tank//fs", NameError::EmptyComponent),
        (deep.as_str(), NameError::TooDeep),
    ];
    for (name, why) in cases {
        for kind in [NewResource::Filesystem, NewResource::Volume { size: GIB }] {
            let mut args = CreateResourceArgs::new(name, kind);
            args.parents = true;
            assert_eq!(
                resource_refusal(zfs.create_resource(&args)),
                (ResourceRefusal::BadName(why), None),
                "{name}"
            );
        }
    }
    assert!(log.lock().unwrap().is_empty());
}

#[test]
fn copies_3_is_refused_for_a_resource_that_is_to_be_encrypted_before_any_ancestor_is_created() {
    if !secret_memory() {
        return;
    }
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS), (ENCRYPTED, DMU_OST_ZFS)], vec![], None);
    let raw: Vec<u8> = (100..132).collect();
    let secret = Secret::new(&raw).unwrap();
    let copies_3 = |name: &'static str| {
        let mut args = CreateResourceArgs::new(name, NewResource::Filesystem);
        args.parents = true;
        args.set("copies", 3).unwrap();
        args
    };
    let mut keyed = copies_3("tank/a/keyed");
    keyed.encryption = Some(NewEncryption::new(KeyFormat::Raw, NewKeySource::Key(&secret)));
    let mut ciphered = copies_3("tank/b/ciphered");
    ciphered.set("encryption", "aes-256-gcm").unwrap();
    for args in [keyed, ciphered, copies_3("tank/secret/c/inherits")] {
        assert_eq!(
            refusal(zfs.create_resource(&args)),
            PropertyRefusal::BadValue("must be at most 2, since encrypted datasets cannot have 3 copies"),
            "{}",
            args.name
        );
    }
    assert_eq!(created(&log), []);
    let mut off = copies_3("tank/d/off");
    off.set("encryption", "off").unwrap();
    zfs.create_resource(&off).unwrap();
    zfs.create_resource(&copies_3("tank/e/plain")).unwrap();
    let reads_before = sent(&log, Ioc::ObjsetStats).len();
    let mut two = CreateResourceArgs::new("tank/secret/two", NewResource::Filesystem);
    two.set("copies", 2).unwrap();
    zfs.create_resource(&two).unwrap();
    assert_eq!(sent(&log, Ioc::ObjsetStats).len(), reads_before + 2);
    let names: Vec<String> = created(&log).into_iter().map(|(name, _)| name).collect();
    assert_eq!(
        names,
        ["tank/d", "tank/d/off", "tank/e", "tank/e/plain", "tank/secret/two"]
    );
}

#[test]
fn a_key_that_is_refused_leaves_no_ancestor_created() {
    if !secret_memory() {
        return;
    }
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    let short = Secret::new(&[7; 31]).unwrap();
    let mut args = CreateResourceArgs::new("tank/a/b/c", NewResource::Filesystem);
    args.parents = true;
    args.encryption = Some(NewEncryption::new(KeyFormat::Raw, NewKeySource::Key(&short)));
    assert_eq!(reason(zfs.create_resource(&args)), KeyRefusal::RawKeyLength);
    assert_eq!(created(&log), []);
}

#[test]
fn parents_takes_a_taken_name_as_done_only_when_it_is_of_the_kind_asked_for() {
    let (zfs, log) = kernel(
        &[
            ("tank", DMU_OST_ZFS),
            ("tank/vol", DMU_OST_ZVOL),
            ("tank/fs", DMU_OST_ZFS),
        ],
        vec![],
        None,
    );
    let create = |name, kind| {
        let mut args = CreateResourceArgs::new(name, kind);
        args.parents = true;
        zfs.create_resource(&args)
    };
    let volume = NewResource::Volume { size: GIB };
    create("tank/vol", volume).unwrap();
    create("tank/fs", NewResource::Filesystem).unwrap();
    assert_eq!(
        resource_refusal(create("tank/vol", NewResource::Filesystem)),
        (ResourceRefusal::Exists, Some(Errno::EEXIST))
    );
    assert_eq!(
        resource_refusal(create("tank/fs", volume)),
        (ResourceRefusal::Exists, Some(Errno::EEXIST))
    );
    assert!(created(&log).is_empty());
}

#[test]
fn what_can_refuse_a_create_is_read_before_any_missing_ancestor_is_made() {
    let (zfs, log) = kernel(
        &[("tank", DMU_OST_ZFS), (ENCRYPTED, DMU_OST_ZFS)],
        vec![raidz(1, 12, 3)],
        None,
    );
    let ciphered = |name| {
        let mut args = CreateResourceArgs::new(name, NewResource::Filesystem);
        args.parents = true;
        args.set("encryption", "aes-256-gcm").unwrap();
        args
    };
    assert_eq!(
        refusal(zfs.create_resource(&ciphered("tank/a/b"))),
        PropertyRefusal::BadValue("needs a key of its own, since nothing above it is encrypted")
    );
    assert_eq!(created(&log), []);
    zfs.create_resource(&ciphered("tank/secret/a/b")).unwrap();
    let names: Vec<String> = created(&log).into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["tank/secret/a", "tank/secret/a/b"]);
    let mut volume = CreateResourceArgs::new("tank/c/vol", NewResource::Volume { size: GIB });
    volume.parents = true;
    volume.set("refreservation", "auto").unwrap();
    log.lock().unwrap().clear();
    zfs.create_resource(&volume).unwrap();
    let iocs: Vec<Ioc> = log.lock().unwrap().iter().map(|(ioc, ..)| *ioc).collect();
    let stats = iocs.iter().position(|ioc| *ioc == Ioc::PoolStats).unwrap();
    let first_create = iocs.iter().position(|ioc| *ioc == Ioc::Create).unwrap();
    assert!(stats < first_create, "{iocs:?}");
}

#[test]
fn a_create_s_history_line_shows_each_value_as_it_was_given() {
    let (zfs, log) = kernel(&[("tank", DMU_OST_ZFS)], vec![], None);
    let mut args = CreateResourceArgs::new("tank/new", NewResource::Filesystem);
    args.set("refquota", "none")
        .unwrap()
        .set("compression", "gzip-6")
        .unwrap();
    zfs.create_resource(&args).unwrap();
    assert_eq!(
        logged(&log),
        [r#"p: zfs create tank/new with properties: {"refquota":"none","compression":"gzip-6"}"#]
    );
}
