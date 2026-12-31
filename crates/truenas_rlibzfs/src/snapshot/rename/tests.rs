// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::testing::put_nvlist;
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;
use crate::snapshot::model::{Model, kernel, state};

#[test]
fn a_snapshot_is_renamed_only_within_its_resource_and_only_when_it_exists() {
    let (zfs, model) = kernel(Model::new(&[("tank", 1), ("tank/a", 2), ("tank/a@s", 3)], &[]));
    let rename = |snapshot, to| {
        zfs.rename_snapshot(&RenameSnapshotArgs {
            snapshot,
            to,
            recursive: true,
            no_unmount: false,
        })
    };
    let Err(Error::ResourceRefused { reason, .. }) = rename("tank/a@s", "tank/b@s") else {
        panic!("renamed");
    };
    assert_eq!(reason, ResourceRefusal::OtherResource("tank/a".to_owned()));
    assert_eq!(
        rename("tank/a@gone", "tank/a@t").unwrap_err().errno(),
        Some(Errno::ENOENT)
    );
    assert!(state(&model).changes().is_empty());
    rename("tank/a@s", "tank/a@t").unwrap();
    let model = state(&model);
    let changes = model.changes();
    assert_eq!((changes[0].0, changes[0].1.as_str()), (Ioc::Rename, "tank/a@s"));
    assert_eq!(model.history(), ["p: zfs rename -r tank/a@s -> tank/a@t"]);
}

#[test]
fn a_rename_to_the_name_it_has_is_refused_before_anything_is_sent_for_a_snapshot_as_for_a_pool_s_root() {
    let (zfs, model) = kernel(Model::new(
        &[("tank", 1), ("tank/a", 2), ("tank/a@s", 3), ("tank/a@%t", 4)],
        &[],
    ));
    for snapshot in ["tank/a@s", "tank/a@%t"] {
        let e = zfs
            .rename_snapshot(&RenameSnapshotArgs {
                snapshot,
                to: snapshot,
                recursive: true,
                no_unmount: false,
            })
            .unwrap_err();
        assert!(
            matches!(
                &e,
                Error::ResourceRefused {
                    reason: ResourceRefusal::SameName,
                    ..
                }
            ),
            "{e:?}"
        );
    }
    let e = zfs
        .rename_resource(&crate::RenameResourceArgs {
            resource: "tank",
            to: "tank",
            ..crate::RenameResourceArgs::default()
        })
        .unwrap_err();
    assert!(
        matches!(
            &e,
            Error::ResourceRefused {
                reason: ResourceRefusal::SameName,
                ..
            }
        ),
        "{e:?}"
    );
    assert!(state(&model).sent.is_empty());
}

#[test]
fn a_snapshot_left_mounted_is_renamed_with_the_kernel_s_no_unmount_bit_and_logged_with_u() {
    let cookies = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&cookies);
    let zfs = Zfs::fake(move |ioc, cmd, _, dst| match ioc {
        Ioc::ObjsetStats => Ok(()),
        Ioc::Rename => {
            seen.lock().unwrap().push(cmd.zc_cookie);
            Ok(())
        }
        Ioc::LogHistory => put_nvlist(cmd, dst, &NvList::new()),
        _ => panic!("unexpected {ioc}"),
    });
    for (no_unmount, recursive) in [(true, true), (true, false), (false, true)] {
        zfs.rename_snapshot(&RenameSnapshotArgs {
            snapshot: "tank/a@s",
            to: "tank/a@t",
            recursive,
            no_unmount,
        })
        .unwrap();
    }
    assert_eq!(*cookies.lock().unwrap(), [3, 2, 1]);
    let (zfs, model) = kernel(Model::new(&[("tank", 1), ("tank/a", 2), ("tank/a@s", 3)], &[]));
    zfs.rename_snapshot(&RenameSnapshotArgs {
        snapshot: "tank/a@s",
        to: "tank/a@t",
        recursive: true,
        no_unmount: true,
    })
    .unwrap();
    assert_eq!(state(&model).history(), ["p: zfs rename -u -r tank/a@s -> tank/a@t"]);
}
