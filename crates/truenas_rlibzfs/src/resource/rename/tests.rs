// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CString;
use std::path::Path;

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;
use crate::resource::mounts::fake;
use crate::resource::name::NameError;
use crate::resource::tests::Scratch;
use crate::snapshot::model::{Model, kernel, prop_entry, state};

fn rename<'a>(from: &'a str, to: &'a str) -> RenameResourceArgs<'a> {
    RenameResourceArgs {
        resource: from,
        to,
        ..RenameResourceArgs::default()
    }
}

fn mountpoint(point: &Path, source: &str) -> NvList {
    let value = CString::new(point.to_str().unwrap()).unwrap();
    let mut props = NvList::new();
    props.push("mountpoint", prop_entry(value, Some(source))).unwrap();
    props
}

#[test]
fn a_rename_it_cannot_make_is_refused_before_anything_is_changed() {
    let _mounts = fake::install();
    let model = Model::new(
        &[
            ("tank", 1),
            ("tank/a", 2),
            ("tank/a@s", 3),
            ("tank/c", 4),
            ("tank/v", 5),
        ],
        &["tank/v"],
    );
    let (zfs, model) = kernel(model);
    let deep = format!("tank{}", "/x".repeat(50));
    let cases = [
        (rename("tank/a@s", "tank/b"), "tank/a@s", None),
        (rename("tank", "tank/b"), "tank", Some(ResourceRefusal::IsPool)),
        (rename("tank/a", "tank"), "tank", Some(ResourceRefusal::IsPool)),
        (rename("tank/a", "tank/b%x"), "tank/b%x", None),
        (
            rename("tank/a", &deep),
            &deep,
            Some(ResourceRefusal::BadName(NameError::TooDeep)),
        ),
        (rename("tank/a", "tank/a"), "tank/a", Some(ResourceRefusal::SameName)),
        (
            rename("tank/a", "other/a"),
            "other/a",
            Some(ResourceRefusal::OtherPool("tank/a".into())),
        ),
        (
            rename("tank/a", "tank/a/b"),
            "tank/a/b",
            Some(ResourceRefusal::BeneathItself("tank/a".into())),
        ),
        (
            RenameResourceArgs {
                no_unmount: true,
                force_unmount: true,
                ..rename("tank/a", "tank/b")
            },
            "tank/a",
            Some(ResourceRefusal::ForcedButLeftMounted),
        ),
        (rename("tank/a", "tank/c"), "tank/c", Some(ResourceRefusal::Exists)),
        (
            RenameResourceArgs {
                parents: true,
                ..rename("tank/a", "tank/c")
            },
            "tank/c",
            Some(ResourceRefusal::Exists),
        ),
        (
            rename("tank/a", "tank/m/b"),
            "tank/m/b",
            Some(ResourceRefusal::NoParent("tank/m".into())),
        ),
        (
            rename("tank/a", "tank/v/b"),
            "tank/v/b",
            Some(ResourceRefusal::ParentNotFilesystem("tank/v".into())),
        ),
    ];
    for (args, refused, expected) in cases {
        let Err(Error::ResourceRefused { resource, reason }) = zfs.rename_resource(&args) else {
            panic!("{args:?} was not refused");
        };
        assert_eq!(resource, refused, "{args:?}");
        match expected {
            Some(expected) => assert_eq!(reason, expected, "{args:?}"),
            None => assert!(matches!(reason, ResourceRefusal::BadName(_)), "{args:?}: {reason:?}"),
        }
    }
    assert!(state(&model).changes().is_empty());
}

#[test]
fn a_tree_goes_to_its_new_name_and_the_old_mount_points_it_took_from_its_parent_go_deepest_first() {
    let _mounts = fake::install();
    let scratch = Scratch::new("rename-tree");
    let mut model = Model::new(
        &[
            ("tank", 1),
            ("tank/t", 2),
            ("tank/t/a", 3),
            ("tank/t/a@s", 4),
            ("tank/t/b", 5),
            ("tank/t-x", 6),
        ],
        &[],
    );
    for name in ["tank", "tank/t", "tank/t/a", "tank/t-x"] {
        model.props.insert(name.into(), mountpoint(&scratch.0, "tank"));
    }
    model
        .props
        .insert("tank/t/b".into(), mountpoint(&scratch.0.join("b"), "tank/t/b"));
    for dir in ["t/a", "b", "t-x"] {
        std::fs::create_dir_all(scratch.0.join(dir)).unwrap();
    }
    let (zfs, model) = kernel(model);
    zfs.rename_resource(&rename("tank/t", "tank/tu")).unwrap();
    let state = state(&model);
    let changes: Vec<(Ioc, String)> = state.changes().into_iter().map(|(ioc, name, _)| (ioc, name)).collect();
    assert_eq!(changes, [(Ioc::Rename, "tank/t".to_owned())]);
    assert_eq!(
        state.resources.keys().collect::<Vec<_>>(),
        ["tank", "tank/t-x", "tank/tu", "tank/tu/a", "tank/tu/a@s", "tank/tu/b"]
    );
    assert_eq!(state.history(), ["p: zfs rename tank/t -> tank/tu"]);
    assert!(!scratch.0.join("t").exists());
    assert!(scratch.0.join("b").exists());
    assert!(scratch.0.join("t-x").exists());
}

#[test]
fn missing_ancestors_are_created_shallowest_first_and_the_flags_are_logged_as_zfs_rename_has_them() {
    let _mounts = fake::install();
    let model = Model::new(&[("tank", 1), ("tank/x", 2), ("tank/v", 3)], &["tank/v"]);
    let (zfs, model) = kernel(model);
    zfs.rename_resource(&RenameResourceArgs {
        parents: true,
        no_unmount: true,
        ..rename("tank/v", "tank/x/y/z/v")
    })
    .unwrap();
    zfs.rename_resource(&RenameResourceArgs {
        force_unmount: true,
        ..rename("tank/x/y/z/v", "tank/w")
    })
    .unwrap();
    let state = state(&model);
    let changes: Vec<(Ioc, String)> = state.changes().into_iter().map(|(ioc, name, _)| (ioc, name)).collect();
    assert_eq!(
        changes,
        [
            (Ioc::Create, "tank/x/y".to_owned()),
            (Ioc::Create, "tank/x/y/z".to_owned()),
            (Ioc::Rename, "tank/v".to_owned()),
            (Ioc::Rename, "tank/x/y/z/v".to_owned()),
        ]
    );
    assert_eq!(
        state.history(),
        [
            "p: zfs rename -u -p tank/v -> tank/x/y/z/v",
            "p: zfs rename -f tank/x/y/z/v -> tank/w",
        ]
    );
}

#[test]
fn a_rename_the_kernel_refuses_logs_nothing_and_removes_no_mount_point() {
    let _mounts = fake::install();
    let scratch = Scratch::new("rename-refused");
    let mut model = Model::new(&[("tank", 1), ("tank/t", 2)], &[]);
    model.props.insert("tank/t".into(), mountpoint(&scratch.0, "tank"));
    model.failing = Some((Ioc::Rename, Errno::EACCES));
    std::fs::create_dir_all(scratch.0.join("t")).unwrap();
    let (zfs, model) = kernel(model);
    let error = zfs.rename_resource(&rename("tank/t", "tank/u")).unwrap_err();
    assert_eq!(error.errno(), Some(Errno::EACCES));
    let state = state(&model);
    assert!(state.history().is_empty());
    assert_eq!(state.resources.keys().collect::<Vec<_>>(), ["tank", "tank/t"]);
    assert!(scratch.0.join("t").exists());
}
