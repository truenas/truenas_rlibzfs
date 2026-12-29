// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use common::{
    Live, Scratch, as_root, as_user, create_filesystem, create_snapshot_tree, create_volume, live, run, soon,
};
use truenas_rlibzfs::{
    CloneSnapshotArgs, CreateSnapshotsArgs, DestroySnapshotsArgs, Errno, HoldSnapshotsArgs, NewSnapshots,
    ReleaseHoldsArgs, RenameSnapshotArgs, RollbackResourceArgs, SnapshotTree, Snapshots,
};

fn listed(top: &str, types: &str) -> Vec<String> {
    let mut names: Vec<String> = run("zfs", &["list", "-H", "-o", "name", "-t", types, "-r", top])
        .lines()
        .map(|name| name.strip_prefix(top).unwrap().to_owned())
        .collect();
    names.sort();
    names
}

fn tree(live: &Live, top: &str) {
    for child in ["a", "a/x", "b", "b/y"] {
        create_filesystem(live, &format!("{top}/{child}"), &[], true);
    }
    create_volume(live, &format!("{top}/v"), 8 << 20);
    run("udevadm", &["settle"]);
}

#[test]
fn a_tree_snapshotted_here_holds_the_snapshots_zfs_snapshot_r_takes_but_beneath_those_excluded() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "snapshot-tree", &[]);
    let top = scratch.0.as_str();
    tree(&live, top);
    run("zfs", &["snapshot", "-r", &format!("{top}@cli")]);
    let tree = |name, exclude| {
        NewSnapshots::Tree(SnapshotTree {
            resource: top,
            name,
            exclude,
        })
    };
    let taken = live
        .zfs
        .create_snapshots(&CreateSnapshotsArgs {
            snapshots: tree("ours", &[]),
            user_props: &[("user:note", "taken here")],
        })
        .unwrap();
    assert_eq!(taken.len(), 6);
    let excluded = format!("{top}/b");
    live.zfs
        .create_snapshots(&CreateSnapshotsArgs {
            snapshots: tree("some", &[excluded.as_str()]),
            user_props: &[],
        })
        .unwrap();
    let snapshots = listed(top, "snapshot");
    let of = |name: &str| -> Vec<String> {
        snapshots
            .iter()
            .filter_map(|snapshot| snapshot.strip_suffix(&format!("@{name}")).map(str::to_owned))
            .collect()
    };
    assert_eq!(of("ours"), of("cli"));
    assert_eq!(of("some"), ["/a/x", "/a", "/v", ""]);
    for snapshot in &taken {
        assert_eq!(
            run("zfs", &["get", "-H", "-o", "value", "user:note", snapshot]).trim(),
            "taken here"
        );
    }
    run("udevadm", &["settle"]);
}

#[test]
fn holds_placed_here_are_those_zfs_holds_lists_and_a_temporary_hold_goes_when_dropped() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "snapshot-holds", &[]);
    let top = scratch.0.as_str();
    create_filesystem(&live, &format!("{top}/a"), &[], true);
    create_snapshot_tree(&live, top, "s", &[]);
    let holds = || -> Vec<String> {
        let mut holds: Vec<String> = run("zfs", &["holds", "-rH", &format!("{top}@s")])
            .lines()
            .map(|line| {
                let mut fields = line.split('\t');
                let snapshot = fields.next().unwrap().strip_prefix(top).unwrap();
                format!("{snapshot} {}", fields.next().unwrap())
            })
            .collect();
        holds.sort();
        holds
    };
    let tree = Snapshots::Tree(SnapshotTree {
        resource: top,
        name: "s",
        exclude: &[],
    });
    let skipped = live
        .zfs
        .hold_snapshots(&HoldSnapshotsArgs {
            snapshots: tree,
            tag: "keep",
        })
        .unwrap();
    assert!(skipped.is_empty(), "{skipped:?}");
    let temporary = live
        .zfs
        .hold_snapshots_temporarily(&HoldSnapshotsArgs {
            snapshots: Snapshots::Named(&[&format!("{top}@s")]),
            tag: "while",
        })
        .unwrap();
    assert_eq!(holds(), ["/a@s keep", "@s keep", "@s while"]);
    drop(temporary);
    assert!(soon(|| holds() == ["/a@s keep", "@s keep"]), "{:?}", holds());
    run("zfs", &["hold", "cli", &format!("{top}/a@s")]);
    let named = format!("{top}@s");
    let named = [named.as_str()];
    let release = |snapshots, tag| live.zfs.release_holds(&ReleaseHoldsArgs { snapshots, tag });
    let refused = std::process::Command::new("zfs")
        .args(["release", "-r", "absent", &format!("{top}@s")])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("no such tag on this dataset"));
    assert_eq!(release(tree, Some("absent")).unwrap_err().errno(), Some(Errno::ESRCH));
    assert_eq!(
        release(Snapshots::Named(&named), Some("cli")).unwrap_err().errno(),
        Some(Errno::ESRCH)
    );
    assert_eq!(holds(), ["/a@s cli", "/a@s keep", "@s keep"]);
    release(tree, Some("cli")).unwrap();
    assert_eq!(holds(), ["/a@s keep", "@s keep"]);
    release(tree, None).unwrap();
    assert!(holds().is_empty());
}

#[test]
fn snapshots_destroyed_here_go_all_together_or_none_past_any_that_are_gone_and_lose_their_holds_only_when_asked() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "snapshot-destroy", &[]);
    let top = scratch.0.as_str();
    create_filesystem(&live, &format!("{top}/a"), &[], true);
    for name in ["s", "t"] {
        create_snapshot_tree(&live, top, name, &[]);
    }
    run("zfs", &["hold", "keep", &format!("{top}/a@s")]);
    let named = [format!("{top}@s"), format!("{top}/a@s")];
    let named: Vec<&str> = named.iter().map(String::as_str).collect();
    let mut args = DestroySnapshotsArgs {
        snapshots: Snapshots::Named(&named),
        ..DestroySnapshotsArgs::default()
    };
    assert_eq!(
        live.zfs.destroy_snapshots(&args).unwrap_err().errno(),
        Some(Errno::EBUSY)
    );
    assert_eq!(listed(top, "snapshot"), ["/a@s", "/a@t", "@s", "@t"]);
    args.release_holds = true;
    live.zfs.destroy_snapshots(&args).unwrap();
    assert_eq!(listed(top, "snapshot"), ["/a@t", "@t"]);
    let some_gone = [format!("{top}/none@t"), format!("{top}@s"), format!("{top}@t")];
    let some_gone: Vec<&str> = some_gone.iter().map(String::as_str).collect();
    args.snapshots = Snapshots::Named(&some_gone);
    for left in ["/a@t"; 2] {
        live.zfs.destroy_snapshots(&args).unwrap();
        assert_eq!(listed(top, "snapshot"), [left]);
    }
    live.zfs
        .destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: Snapshots::All {
                resource: top,
                recursive: true,
            },
            ..DestroySnapshotsArgs::default()
        })
        .unwrap();
    assert!(listed(top, "snapshot").is_empty());
}

#[test]
fn a_rollback_here_that_destroys_what_is_newer_leaves_what_zfs_rollback_r_leaves() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "snapshot-rollback", &[]);
    let top = scratch.0.as_str();
    for twin in ["ours", "cli"] {
        let fs = format!("{top}/{twin}");
        run("zfs", &["create", &fs]);
        for name in ["a", "b", "c"] {
            run("zfs", &["snapshot", &format!("{fs}@{name}")]);
            run("zfs", &["bookmark", &format!("{fs}@{name}"), &format!("{fs}#{name}")]);
        }
    }
    let ours = format!("{top}/ours");
    let plain = live.zfs.rollback_resource(&RollbackResourceArgs {
        snapshot: &format!("{ours}@a"),
        destroy_newer: false,
        ..RollbackResourceArgs::default()
    });
    assert_eq!(plain.unwrap_err().errno(), Some(Errno::EEXIST));
    live.zfs
        .rollback_resource(&RollbackResourceArgs {
            snapshot: &format!("{ours}@a"),
            destroy_newer: true,
            ..RollbackResourceArgs::default()
        })
        .unwrap();
    run("zfs", &["rollback", "-r", &format!("{top}/cli@a")]);
    for types in ["snapshot", "bookmark"] {
        assert_eq!(listed(&ours, types), listed(&format!("{top}/cli"), types), "{types}");
    }
    assert_eq!(listed(&ours, "snapshot"), ["@a"]);
}

#[test]
fn a_snapshot_renamed_here_recursively_is_renamed_where_zfs_rename_r_renames_it() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "snapshot-rename", &[]);
    let top = scratch.0.as_str();
    for twin in ["ours", "cli"] {
        let fs = format!("{top}/{twin}");
        for child in ["", "/a", "/b"] {
            run("zfs", &["create", &format!("{fs}{child}")]);
        }
        run("zfs", &["snapshot", "-r", &format!("{fs}@old")]);
        run("zfs", &["destroy", &format!("{fs}/b@old")]);
        run("zfs", &["snapshot", &format!("{fs}/b@kept")]);
    }
    let ours = format!("{top}/ours");
    live.zfs
        .rename_snapshot(&RenameSnapshotArgs {
            snapshot: &format!("{ours}@old"),
            to: &format!("{ours}@new"),
            recursive: true,
            no_unmount: false,
        })
        .unwrap();
    run(
        "zfs",
        &["rename", "-r", &format!("{top}/cli@old"), &format!("{top}/cli@new")],
    );
    assert_eq!(listed(&ours, "snapshot"), listed(&format!("{top}/cli"), "snapshot"));
    assert_eq!(listed(&ours, "snapshot"), ["/a@new", "/b@kept", "@new"]);
}

#[test]
fn clones_made_and_promoted_here_have_the_origins_and_reservation_zfs_clone_and_zfs_promote_give_them() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let scratch = Scratch::create(&live, "snapshot-clone", &[]);
    let top = scratch.0.as_str();
    let get = |prop: &str, resource: &str| {
        run("zfs", &["get", "-Hp", "-o", "value", prop, resource])
            .trim()
            .to_owned()
    };
    let (origin, clone) = (format!("{top}/o"), format!("{top}/c"));
    run("zfs", &["create", &origin]);
    run("zfs", &["snapshot", &format!("{origin}@s")]);
    let snapshot = format!("{origin}@s");
    let mut args = CloneSnapshotArgs::new(&snapshot, &clone);
    args.set("user:note", "cloned here").unwrap();
    live.zfs.clone_snapshot(&args).unwrap();
    assert_eq!(get("origin", &clone), snapshot);
    assert_eq!(get("user:note", &clone), "cloned here");
    live.zfs.promote_clone(&clone).unwrap();
    assert_eq!(get("origin", &origin), format!("{clone}@s"));
    run(
        "zfs",
        &[
            "create",
            "-s",
            "-V",
            "16M",
            "-o",
            "volblocksize=8K",
            &format!("{top}/v"),
        ],
    );
    let snapshot = format!("{top}/v@s");
    run("zfs", &["snapshot", &snapshot]);
    let ours = format!("{top}/vours");
    let mut auto = CloneSnapshotArgs::new(&snapshot, &ours);
    auto.set("refreservation", "auto").unwrap();
    live.zfs.clone_snapshot(&auto).unwrap();
    run(
        "zfs",
        &["clone", "-o", "refreservation=auto", &snapshot, &format!("{top}/vcli")],
    );
    let reserved = get("refreservation", &ours);
    assert_eq!(reserved, get("refreservation", &format!("{top}/vcli")));
    assert!(reserved.parse::<u64>().unwrap() > 16 << 20, "{reserved}");
    run("udevadm", &["settle"]);
}

#[test]
fn a_user_without_permission_is_refused_each_change_with_eperm_and_nothing_changes() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let fs = format!("{}/order", live.pool);
    let before = listed(&fs, "snapshot");
    let first = format!("{fs}@k");
    let named = [first.as_str()];
    let eperm = Some(Errno::EPERM);
    let new = format!("{fs}@new");
    let results = [
        live.zfs
            .create_snapshots(&CreateSnapshotsArgs {
                snapshots: NewSnapshots::Named(&[new.as_str()]),
                user_props: &[],
            })
            .map(drop),
        live.zfs
            .hold_snapshots(&HoldSnapshotsArgs {
                snapshots: Snapshots::Named(&named),
                tag: "keep",
            })
            .map(drop),
        live.zfs.destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: Snapshots::Named(&named),
            ..DestroySnapshotsArgs::default()
        }),
        live.zfs.rollback_resource(&RollbackResourceArgs {
            snapshot: &format!("{fs}@o"),
            destroy_newer: false,
            ..RollbackResourceArgs::default()
        }),
        live.zfs.rename_snapshot(&RenameSnapshotArgs {
            snapshot: &first,
            to: &new,
            recursive: false,
            no_unmount: false,
        }),
        live.zfs
            .clone_snapshot(&CloneSnapshotArgs::new(&first, &format!("{fs}-clone"))),
        live.zfs.promote_clone(&fs),
    ];
    for (at, result) in results.into_iter().enumerate() {
        assert_eq!(
            result.as_ref().err().and_then(|e| e.errno()),
            eperm,
            "call {at}: {result:?}"
        );
    }
    assert_eq!(listed(&fs, "snapshot"), before);
}
