// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::testing::zeroed;

#[test]
fn an_option_is_unset_until_c_sets_it_on_or_off() {
    let taken = |options: rlibzfs_mount_options| unsafe { options.take() }.unwrap();
    assert_eq!(taken(zeroed()), MountOptions::default());
    let options = rlibzfs_mount_options {
        atime: MaybeUninit::new(rlibzfs_tristate::RLIBZFS_NO),
        exec: MaybeUninit::new(rlibzfs_tristate::RLIBZFS_YES),
        ..zeroed()
    };
    assert_eq!(
        taken(options),
        MountOptions {
            atime: Some(false),
            exec: Some(true),
            ..MountOptions::default()
        }
    );
}

#[test]
fn extended_attributes_are_kept_where_c_says() {
    use rlibzfs_mount_xattr::*;
    let kept = [
        (RLIBZFS_MOUNT_XATTR_UNSET, None),
        (RLIBZFS_MOUNT_XATTR_OFF, Some(MountXattr::Off)),
        (RLIBZFS_MOUNT_XATTR_SA, Some(MountXattr::Sa)),
        (RLIBZFS_MOUNT_XATTR_DIR, Some(MountXattr::Dir)),
    ];
    for (c, rust) in kept {
        assert_eq!(unsafe { MaybeUninit::new(c).take() }.unwrap(), rust);
    }
}
