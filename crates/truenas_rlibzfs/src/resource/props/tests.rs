// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn a_mount_point_of_slash_gives_way_to_an_alternate_root_or_an_inherited_path() {
    assert_eq!(mountpoint("tank", "/", "tank", None), "/");
    assert_eq!(mountpoint("tank", "/", "tank", Some("/mnt")), "/mnt");
    assert_eq!(mountpoint("tank/a/b", "/", "tank", None), "/a/b");
    assert_eq!(mountpoint("tank/a", "/", "tank", Some("/mnt")), "/mnt/a");
}

#[test]
fn an_alternate_root_of_slash_or_none_adds_nothing() {
    for altroot in [None, Some("/"), Some("-")] {
        assert_eq!(mountpoint("tank/a", "/tank", "tank", altroot), "/tank/a");
    }
}

#[test]
fn a_received_mount_point_is_not_extended_by_the_path_beneath_its_source() {
    assert_eq!(mountpoint("tank/a/b", "/r", RECVD, Some("/mnt")), "/mnt/r");
}
