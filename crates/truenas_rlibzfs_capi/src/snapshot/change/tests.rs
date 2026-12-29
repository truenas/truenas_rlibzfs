// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::testing::{refusal, zeroed};

fn pick(select: rlibzfs_snapshot_select, given: rlibzfs_snapshot_selection) -> Result<Selection<'static>, Fail> {
    let select = MaybeUninit::new(select);
    unsafe { Selection::take(rlibzfs_snapshot_selection { select, ..given }) }
}

#[test]
fn snapshots_are_picked_as_c_says() {
    use rlibzfs_snapshot_select::*;
    let names = [c"tank@1".as_ptr(), c"tank/a@1".as_ptr()];
    let named = rlibzfs_snapshot_selection {
        names: names.as_ptr(),
        num_names: 2,
        ..zeroed()
    };
    let picked = unsafe { Selection::take(named) }.unwrap();
    assert!(matches!(picked.snapshots(), Snapshots::Named(["tank@1", "tank/a@1"])));
    let exclude = [c"tank/b".as_ptr()];
    let tree = rlibzfs_snapshot_selection {
        resource: c"tank".as_ptr(),
        name: c"1".as_ptr(),
        exclude: exclude.as_ptr(),
        num_exclude: 1,
        ..zeroed()
    };
    let picked = pick(RLIBZFS_SNAPSHOT_SELECT_TREE, tree).unwrap();
    let expected = SnapshotTree {
        resource: "tank",
        name: "1",
        exclude: &["tank/b"],
    };
    assert!(matches!(picked.snapshots(), Snapshots::Tree(tree) if tree == expected));
    assert!(matches!(picked.new_snapshots().unwrap(), NewSnapshots::Tree(tree) if tree == expected));
    for recursive in [false, true] {
        let all = rlibzfs_snapshot_selection {
            resource: c"tank".as_ptr(),
            recursive: MaybeUninit::new(recursive),
            ..zeroed()
        };
        let picked = pick(RLIBZFS_SNAPSHOT_SELECT_ALL, all).unwrap();
        assert!(
            matches!(picked.snapshots(), Snapshots::All { resource: "tank", recursive: taken } if taken == recursive)
        );
        assert_eq!(
            refusal(picked.new_snapshots()),
            "snapshots.select picks snapshots that exist"
        );
    }
}

#[test]
fn a_field_that_the_choice_does_not_use_is_refused_rather_than_ignored() {
    use rlibzfs_snapshot_select::*;
    let names = [c"tank@1".as_ptr()];
    let named = rlibzfs_snapshot_selection {
        names: names.as_ptr(),
        num_names: 1,
        ..zeroed()
    };
    let resource = rlibzfs_snapshot_selection {
        resource: c"tank".as_ptr(),
        ..zeroed()
    };
    let name = rlibzfs_snapshot_selection {
        name: c"1".as_ptr(),
        ..zeroed()
    };
    let exclude = rlibzfs_snapshot_selection {
        exclude: names.as_ptr(),
        num_exclude: 1,
        ..zeroed()
    };
    let recursive = rlibzfs_snapshot_selection {
        recursive: MaybeUninit::new(true),
        ..zeroed()
    };
    for (field, given, users) in [
        ("names", named, vec![RLIBZFS_SNAPSHOT_SELECT_NAMED]),
        (
            "resource",
            resource,
            vec![RLIBZFS_SNAPSHOT_SELECT_TREE, RLIBZFS_SNAPSHOT_SELECT_ALL],
        ),
        ("name", name, vec![RLIBZFS_SNAPSHOT_SELECT_TREE]),
        ("exclude", exclude, vec![RLIBZFS_SNAPSHOT_SELECT_TREE]),
        ("recursive", recursive, vec![RLIBZFS_SNAPSHOT_SELECT_ALL]),
    ] {
        for select in [
            RLIBZFS_SNAPSHOT_SELECT_NAMED,
            RLIBZFS_SNAPSHOT_SELECT_TREE,
            RLIBZFS_SNAPSHOT_SELECT_ALL,
        ] {
            let stray = format!("{field} is given, but not for {select:?}");
            let refused = matches!(pick(select, given), Err(Fail::Argument { name, why })
                if format!("{name} {why}") == stray);
            assert_eq!(refused, !users.contains(&select), "{field} for {select:?}");
        }
    }
}

#[test]
fn a_tree_without_a_resource_or_a_name_is_refused() {
    use rlibzfs_snapshot_select::RLIBZFS_SNAPSHOT_SELECT_TREE;
    let resource = c"tank".as_ptr();
    assert_eq!(
        refusal(pick(
            RLIBZFS_SNAPSHOT_SELECT_TREE,
            rlibzfs_snapshot_selection { resource, ..zeroed() }
        )),
        "name is not given"
    );
    assert_eq!(
        refusal(pick(
            RLIBZFS_SNAPSHOT_SELECT_TREE,
            rlibzfs_snapshot_selection {
                name: resource,
                ..zeroed()
            }
        )),
        "resource is not given"
    );
}
