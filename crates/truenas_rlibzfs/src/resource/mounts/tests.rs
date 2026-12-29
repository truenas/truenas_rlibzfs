// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::collections::HashMap;
use std::sync::Mutex;

use truenas_zfs_ioctl::testing::zfs_source;

use super::*;
use crate::pool::explain::tests::Token::{Ident, Punct, Str};
use crate::pool::explain::tests::{body, lex};

fn linux_options(header: &str) -> HashMap<String, String> {
    let tokens = lex(header);
    let (mut options, mut other_os) = (HashMap::new(), false);
    for at in tokens.windows(4) {
        match at {
            [Punct('#'), Ident(directive), ..] if directive == "elif" || directive == "else" => other_os = true,
            [Punct('#'), Ident(directive), ..] if directive == "endif" => other_os = false,
            [Punct('#'), Ident(directive), Ident(name), Str(value)] if directive == "define" && !other_os => {
                options.entry(name.clone()).or_insert_with(|| value.clone());
            }
            _ => {}
        }
    }
    options
}

#[test]
fn each_property_is_checked_against_the_options_get_numeric_property_checks_on_linux() {
    let (Some(source), Some(header)) = (
        zfs_source("lib/libzfs/libzfs_dataset.c"),
        zfs_source("include/sys/mntent.h"),
    ) else {
        return;
    };
    let options = linux_options(&header);
    let option = |name: &str| options.get(name).unwrap_or_else(|| panic!("no {name}")).clone();
    let mut theirs = Vec::new();
    let (mut case, mut on) = (None, None);
    for at in lex(body(&source, "\nget_numeric_property(", "\n}\n")).windows(3) {
        match at {
            [Ident(word), Ident(prop), Punct(':')] if word == "case" => case = prop.strip_prefix("ZFS_PROP_"),
            [Ident(var), Punct('='), Ident(name)] if var == "mntopt_on" && name.starts_with("MNTOPT_") => {
                on = Some(option(name));
            }
            [Ident(var), Punct('='), Ident(name)] if var == "mntopt_off" && name.starts_with("MNTOPT_") => {
                let prop = case.and_then(|case| ZfsProp::from_name(&case.to_lowercase()));
                theirs.push((prop.unwrap(), on.take().unwrap(), option(name)));
            }
            _ => {}
        }
    }
    let mut ours: Vec<_> = MOUNT_OPTIONS
        .iter()
        .map(|&(prop, on, off)| (prop, on.to_owned(), off.to_owned()))
        .collect();
    ours.sort();
    theirs.sort();
    assert_eq!(ours, theirs);
}

#[test]
fn a_property_takes_the_mount_s_value_only_for_an_option_against_it_shown_by_its_whole_name() {
    let options = |attr: MountAttr, sb: SbFlags, zfs: &[&str]| ShownOptions {
        attr: Some(attr),
        sb: Some(sb),
        zfs: Some(zfs.iter().map(|option| (*option).to_owned()).collect()),
    };
    let off = options(
        MountAttr::RDONLY | MountAttr::NOSUID | MountAttr::NODEV | MountAttr::NOEXEC | MountAttr::NOATIME,
        SbFlags::empty(),
        &["noxattr", "posixacl", "casesensitive"],
    );
    let superblock = options(MountAttr::empty(), SbFlags::RDONLY, &["xattr=sa"]);
    let strict = options(MountAttr::STRICTATIME, SbFlags::empty(), &[]);
    let cases = [
        (&off, ZfsProp::Readonly, 0, Some(1)),
        (&off, ZfsProp::Readonly, 1, None),
        (&off, ZfsProp::Setuid, 1, Some(0)),
        (&off, ZfsProp::Devices, 1, Some(0)),
        (&off, ZfsProp::Exec, 1, Some(0)),
        (&off, ZfsProp::Atime, 1, Some(0)),
        (&off, ZfsProp::Relatime, 0, None),
        (&off, ZfsProp::Relatime, 1, None),
        (&off, ZfsProp::Xattr, 2, Some(0)),
        (&off, ZfsProp::Xattr, 0, None),
        (&off, ZfsProp::Nbmand, 0, None),
        (&off, ZfsProp::Compression, 0, None),
        (&superblock, ZfsProp::Readonly, 0, Some(1)),
        (&superblock, ZfsProp::Relatime, 0, Some(1)),
        (&superblock, ZfsProp::Atime, 0, None),
        (&superblock, ZfsProp::Xattr, 0, Some(1)),
        (&strict, ZfsProp::Readonly, 1, Some(0)),
        (&strict, ZfsProp::Relatime, 0, None),
        (&ShownOptions::default(), ZfsProp::Readonly, 1, None),
    ];
    for (mount, prop, value, expected) in cases {
        assert_eq!(mount.overrides(prop, value), expected, "{prop:?} {value} on {mount:?}");
    }
}

fn first_mount(slot: &Mutex<MountTable>, name: &str) -> Option<MountAttr> {
    let options = MountLookup::new(slot).options(name, StatmountMask::MNT_BASIC).unwrap();
    options.map(|options| options.attr.unwrap())
}

#[test]
fn a_name_that_a_mount_is_renamed_onto_is_mounted_though_the_table_held_it_as_not_mounted() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().name(2, "tank/old@s");
    mounts.get().mount(10, Some(1), MountAttr::NOEXEC);
    mounts.get().mount(11, Some(2), MountAttr::NOSUID);
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/b"), None);
    assert_eq!(first_mount(&slot, "tank/new@s"), None);
    mounts.get().name(1, "tank/b");
    mounts.get().name(2, "tank/new@s");
    assert_eq!(first_mount(&slot, "tank/b"), Some(MountAttr::NOEXEC));
    assert_eq!(first_mount(&slot, "tank/a"), None);
    assert_eq!(first_mount(&slot, "tank/new@s"), Some(MountAttr::NOSUID));
}

#[test]
fn a_name_that_a_mount_is_renamed_away_from_is_not_mounted_though_the_table_held_it_there() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().mount(10, Some(1), MountAttr::NOEXEC);
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::NOEXEC));
    mounts.get().name(1, "tank/b");
    assert_eq!(first_mount(&slot, "tank/a"), None);
    assert_eq!(first_mount(&slot, "tank/b"), Some(MountAttr::NOEXEC));
}

#[test]
fn a_mount_attached_with_an_older_id_than_a_name_s_first_mount_becomes_its_first_mount() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().mount(20, Some(1), MountAttr::empty());
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::empty()));
    mounts.get().mount(10, Some(1), MountAttr::RDONLY);
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::RDONLY));
}

#[test]
fn a_mount_the_table_had_not_read_yet_is_read_after_newer_mounts_came() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().name(2, "tank/b");
    mounts.get().mount(10, Some(1), MountAttr::empty());
    mounts.get().mount(11, Some(2), MountAttr::RDONLY);
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::empty()));
    mounts.get().mount(12, None, MountAttr::empty());
    assert_eq!(first_mount(&slot, "tank/b"), Some(MountAttr::RDONLY));
}

#[test]
fn a_name_whose_first_mount_goes_while_it_is_read_is_found_at_its_next_mount() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().mount(10, Some(1), MountAttr::empty());
    mounts.get().mount(11, Some(1), MountAttr::RDONLY);
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::empty()));
    mounts.get().unmount_after_next_list(10);
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::RDONLY));
}

#[test]
fn a_name_that_is_not_mounted_costs_a_statmount_for_each_superblock_of_its_pool_and_kind_once_the_mounts_are_known() {
    let mounts = fake::install();
    for id in 1..=5 {
        mounts.get().mount(id, None, MountAttr::empty());
    }
    for (superblock, name) in [(1, "tank/a"), (2, "tank/b"), (3, "other/c"), (4, "tank/a@s")] {
        mounts.get().name(superblock, name);
    }
    for (id, superblock) in [
        (10, Some(1)),
        (11, Some(1)),
        (12, Some(2)),
        (13, None),
        (14, Some(3)),
        (15, Some(4)),
    ] {
        mounts.get().mount(id, superblock, MountAttr::empty());
    }
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/x"), None);
    assert_eq!(mounts.get().calls(), (1, 11));
    for (name, statmounts) in [("tank/x", 2), ("tank/x@t", 1), ("other/y", 1), ("third/z", 0)] {
        assert_eq!(first_mount(&slot, name), None);
        assert_eq!(mounts.get().calls(), (1, statmounts), "{name}");
    }
    mounts.get().mount(16, None, MountAttr::empty());
    mounts.get().unmount(13);
    assert_eq!(first_mount(&slot, "tank/x"), None);
    assert_eq!(mounts.get().calls(), (1, 3), "after other mounts came and went");
    mounts.get().unmount(12);
    assert_eq!(first_mount(&slot, "tank/x"), None);
    assert_eq!(mounts.get().calls(), (1, 1), "after a first mount went");
}

#[test]
fn a_superblock_s_name_is_not_kept_for_another_pool_s_filesystem_that_gets_its_number_later() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().mount(10, Some(1), MountAttr::empty());
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::empty()));
    mounts.get().unmount(10);
    mounts.get().name(1, "other/b");
    mounts.get().mount(11, Some(1), MountAttr::RDONLY);
    assert_eq!(first_mount(&slot, "other/b"), Some(MountAttr::RDONLY));
    assert_eq!(first_mount(&slot, "tank/a"), None);
    assert_eq!(slot.into_inner().unwrap().supers.len(), 1);
}

#[test]
fn a_mount_of_another_filesystem_is_not_taken_for_one_of_zfs() {
    let mut table = MountTable::default();
    for id in listmount(LSMT_ROOT, false).unwrap() {
        let superblock = table.superblock(id).unwrap();
        if let Ok(mount) = statmount(id, StatmountMask::FS_TYPE) {
            assert_eq!(
                superblock.is_some(),
                mount.fs_type.as_deref() == Some("zfs"),
                "{mount:?}"
            );
        }
    }
}

#[test]
fn a_look_for_a_snapshot_that_is_not_mounted_does_not_start_the_scan_for_filesystems_again() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().mount(10, Some(1), MountAttr::empty());
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/b"), None);
    let mut table = slot.into_inner().unwrap();
    table.refresh("tank/b@s").unwrap();
    assert_eq!(table.scanned, 1);
}

fn ids(mounts: Result<Vec<ResourceMount>, Error>) -> Vec<u64> {
    mounts.unwrap().iter().map(|mount| mount.id).collect()
}

#[test]
fn every_mount_of_a_resource_is_found_however_it_came_and_each_costs_one_statmount_more_than_the_first_s_name() {
    let mounts = fake::install();
    for (superblock, name) in [(1, "tank/a"), (2, "tank/b"), (3, "tank/a/x")] {
        mounts.get().name(superblock, name);
    }
    for (id, superblock) in [(10, Some(1)), (11, Some(2)), (12, None), (13, Some(3)), (14, Some(1))] {
        mounts.get().mount(id, superblock, MountAttr::empty());
    }
    let slot = Mutex::default();
    let of = |names: &[&str]| ids(MountLookup::new(&slot).mounts_of(names.iter().copied()));
    assert_eq!(of(&["tank/a"]), [10, 14]);
    mounts.get().mount(5, Some(1), MountAttr::empty());
    mounts.get().mount(20, Some(1), MountAttr::empty());
    assert_eq!(of(&["tank/a", "tank/b", "tank/gone"]), [5, 10, 11, 14, 20]);
    mounts.get().calls();
    assert_eq!(of(&["tank/a"]), [5, 10, 14, 20]);
    assert_eq!(mounts.get().calls(), (1, 5));
    mounts.get().name(1, "tank/b");
    mounts.get().name(2, "tank/a");
    assert_eq!(of(&["tank/a"]), [11], "after the two swapped their names");
}

#[test]
fn every_mount_in_a_pool_is_found_though_a_rename_made_the_table_forget_its_name_and_no_other_pool_s_is_asked() {
    let mounts = fake::install();
    for (superblock, name) in [(1, "tank/a"), (2, "tank/b"), (3, "tank/b@s"), (4, "tanker")] {
        mounts.get().name(superblock, name);
    }
    for (id, superblock) in [(10, Some(1)), (11, Some(2)), (12, Some(3)), (13, Some(4)), (14, None)] {
        mounts.get().mount(id, superblock, MountAttr::empty());
    }
    let slot = Mutex::default();
    let tank = || ids(MountLookup::new(&slot).mounts_in("tank", |_| true));
    assert_eq!(tank(), [10, 11, 12]);
    mounts.get().calls();
    assert_eq!(tank(), [10, 11, 12]);
    assert_eq!(mounts.get().calls(), (1, 3));
    mounts.get().name(1, "tank/c");
    mounts.get().name(2, "tank/d");
    assert_eq!(first_mount(&slot, "tank/c"), Some(MountAttr::empty()));
    assert_eq!(tank(), [10, 11, 12], "after two renames");
}

#[test]
fn a_rename_the_table_took_before_a_statmount_failed_still_finds_the_new_name() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().name(2, "tank/b");
    mounts.get().mount(10, Some(1), MountAttr::NOEXEC);
    mounts.get().mount(11, Some(2), MountAttr::RDONLY);
    let slot = Mutex::default();
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::NOEXEC));
    assert_eq!(first_mount(&slot, "tank/b"), Some(MountAttr::RDONLY));
    mounts.get().name(1, "tank/c");
    mounts.get().fail_next_stat(11, Errno::EIO);
    let failed = MountLookup::new(&slot).options("tank/x", StatmountMask::MNT_BASIC);
    assert!(matches!(failed, Err(Error::Mounts(_))), "{failed:?}");
    assert_eq!(first_mount(&slot, "tank/c"), Some(MountAttr::NOEXEC));
    assert_eq!(first_mount(&slot, "tank/a"), None);
}

#[test]
fn a_mount_whose_source_cannot_be_read_fails_every_read_rather_than_seem_unmounted_after_the_first() {
    let mounts = fake::install();
    mounts.get().name(1, "tank/a");
    mounts.get().mount(10, Some(1), MountAttr::NOEXEC);
    mounts.get().without_sources(true);
    let slot = Mutex::default();
    for _ in 0..2 {
        let read = MountLookup::new(&slot).options("tank/a", StatmountMask::MNT_BASIC);
        assert!(matches!(read, Err(Error::Mounts(_))), "{read:?}");
    }
    mounts.get().without_sources(false);
    assert_eq!(first_mount(&slot, "tank/a"), Some(MountAttr::NOEXEC));
}
