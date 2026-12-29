// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::Ioc;

use super::*;
use crate::pool::PoolConfig;
use crate::resource::ZfsType;
use crate::resource::create::tests::{config, raidz};
use crate::resource::name::NameError;
use crate::resource::tests::named_refusal;
use crate::snapshot::model::{Model, kernel, state};

const GIB: u64 = 1 << 30;

fn volumes() -> Model {
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/vol", 2),
            ("tank/vol@s", 3),
            ("tank/fs", 4),
            ("tank/fs@s", 5),
        ],
        &["tank/vol"],
    );
    let mut props = NvList::new();
    for (name, value) in [("volsize", GIB), ("volblocksize", 16384)] {
        let mut entry = NvList::new();
        entry.push("value", value).unwrap();
        props.push(name, NvValue::Nvlist(entry)).unwrap();
    }
    model.props.insert("tank/vol@s".to_owned(), props);
    model.top_level = vec![raidz(1, 12, 4)];
    model
}

#[test]
fn a_clone_takes_its_origins_kind_and_is_refused_what_libzfs_refuses_before_anything_is_sent() {
    let (zfs, model) = kernel(volumes());
    let clone = |target| zfs.clone_snapshot(&CloneSnapshotArgs::new("tank/vol@s", target));
    assert_eq!(
        named_refusal(clone("tank/c%1")),
        (
            "tank/c%1".to_owned(),
            ResourceRefusal::BadName(NameError::ReservedPercent)
        )
    );
    assert_eq!(
        named_refusal(clone("other/c")),
        (
            "other/c".to_owned(),
            ResourceRefusal::OtherPool("tank/vol@s".to_owned())
        )
    );
    assert_eq!(
        named_refusal(clone("tank/vol/c")).1,
        ResourceRefusal::ParentNotFilesystem("tank/vol".to_owned())
    );
    let mut args = CloneSnapshotArgs::new("tank/vol@s", "tank/c");
    args.set("recordsize", 131072u64).unwrap();
    let Err(Error::PropertyRefused { reason, .. }) = zfs.clone_snapshot(&args) else {
        panic!("cloned");
    };
    assert_eq!(reason, PropertyRefusal::NotFor(ZfsType::Volume));
    let Err(Error::PropertyRefused { reason, .. }) = CloneSnapshotArgs::new("tank/fs@s", "tank/c")
        .set("keylocation", "prompt")
        .map(drop)
    else {
        panic!("taken");
    };
    assert_eq!(reason, PropertyRefusal::BadValue("is the origin's for a clone"));
    assert!(state(&model).changes().is_empty());
    let mut args = CloneSnapshotArgs::new("tank/fs@s", "tank/c");
    args.set("user:note", "x").unwrap();
    zfs.clone_snapshot(&args).unwrap();
    let model = state(&model);
    let changes = model.changes();
    assert_eq!((changes[0].0, changes[0].1.as_str()), (Ioc::Clone, "tank/c"));
    assert_eq!(changes[0].2.lookup::<&str>("origin").unwrap(), "tank/fs@s");
    assert_eq!(
        model.history(),
        [r#"p: zfs clone tank/fs@s -> tank/c with properties: {"user:note":"x"}"#]
    );
}

#[test]
fn an_auto_refreservation_on_a_volumes_clone_reserves_for_the_origins_size_on_the_pools_vdevs() {
    let (zfs, model) = kernel(volumes());
    let mut args = CloneSnapshotArgs::new("tank/vol@s", "tank/c");
    args.set("refreservation", "auto").unwrap();
    zfs.clone_snapshot(&args).unwrap();
    let top_level = PoolConfig::new(Ioc::PoolStats, &config(vec![raidz(1, 12, 4)]))
        .unwrap()
        .vdev_tree
        .children;
    let expected = auto_reservation(&top_level, GIB, 16384);
    assert!(expected > GIB);
    let changes = state(&model).changes();
    let props: &NvList = changes[0].2.lookup("props").unwrap();
    assert_eq!(props.lookup::<u64>("refreservation").unwrap(), expected);
}

#[test]
fn a_snapshot_is_not_promoted_and_a_clone_is_promoted_and_logged() {
    let (zfs, model) = kernel(volumes());
    assert_eq!(
        zfs.promote_clone("tank/fs@s").map_err(|e| match e {
            Error::ResourceRefused { reason, .. } => reason,
            other => panic!("{other:?}"),
        }),
        Err(ResourceRefusal::BadName(NameError::UnexpectedSnapshotDelimiter))
    );
    assert!(state(&model).changes().is_empty());
    zfs.promote_clone("tank/fs").unwrap();
    let model = state(&model);
    assert_eq!(model.changes()[0].0, Ioc::Promote);
    assert_eq!(model.history(), ["p: zfs promote tank/fs"]);
}
