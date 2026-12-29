// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

#![allow(missing_docs)]

mod common;

use std::io::Write;
use std::os::fd::AsFd;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use truenas_nvpair::{NvList, NvValue};
use truenas_zfs_ioctl::{
    ChannelProgramArgs, CloneArgs, CreateArgs, CreateKind, DEFAULT_INSTRUCTION_LIMIT, DEFAULT_MEMORY_LIMIT,
    DestroyArgs, DestroySnapshotsArgs, Errno, Error, HoldArgs, PoolCreateArgs, PoolDestroyArgs, REPLAY_RECORD_LEN,
    ROOT_DATASET_PROPS, RecvArgs, ReleaseArgs, RenameArgs, RollbackArgs, SendArgs, SendFlags, SnapshotArgs,
    WrappingKey,
};

use common::{
    Live, Tree, as_root, as_user, exists, file_vdev_root, filesystem, get, holds, list_of, live, run, secret_memory,
    snapshot, soon, text,
};

const AES_256_GCM: u64 = 8;
const KEYFORMAT_HEX: u64 = 2;
const VOLMODE_NONE: u64 = 3;

fn failed(err: Error) -> Vec<(String, Errno)> {
    match err {
        Error::ItemsFailed { failed, more: 0, .. } => failed,
        err => panic!("{err:?}"),
    }
}

fn unique(what: &str) -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    format!("truenas_zfs_ioctl {what} {}-{nanos}", std::process::id())
}

#[test]
fn a_created_filesystem_and_volume_have_the_kind_and_props_they_were_created_with_and_are_not_mounted() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "create");
    let fs_props = list_of(&[("user:made", text("ioctl")), ("quota", NvValue::Uint64(64 << 20))]);
    live.dev
        .create(&CreateArgs {
            name: &tree.0,
            props: Some(&fs_props),
            ..CreateArgs::default()
        })
        .unwrap();
    let vol = tree.at("/vol");
    let vol_props = list_of(&[
        ("volsize", NvValue::Uint64(8 << 20)),
        ("volblocksize", NvValue::Uint64(16384)),
        ("volmode", NvValue::Uint64(VOLMODE_NONE)),
    ]);
    live.dev
        .create(&CreateArgs {
            name: &vol,
            kind: CreateKind::Volume,
            props: Some(&vol_props),
            key: None,
        })
        .unwrap();
    assert_eq!(
        get(&tree.0, "type,user:made,quota,mounted"),
        ["filesystem", "ioctl", "67108864", "no"]
    );
    assert_eq!(
        get(&vol, "type,volsize,volblocksize,volmode"),
        ["volume", "8388608", "16384", "none"]
    );
}

#[test]
fn a_create_whose_property_fails_names_it_and_leaves_no_dataset() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "create-fails");
    let quota = list_of(&[("quota", NvValue::Uint64(1))]);
    let err = live
        .dev
        .create(&CreateArgs {
            name: &tree.0,
            props: Some(&quota),
            ..CreateArgs::default()
        })
        .unwrap_err();
    assert_eq!(failed(err), [("quota".to_owned(), Errno::ENOSPC)]);
    assert!(!exists(&tree.0));
}

#[test]
fn a_key_given_at_create_is_the_one_zfs_load_key_takes_after_an_unload() {
    let Some(live) = live() else { return };
    if !as_root() || !secret_memory() {
        return;
    }
    let tree = Tree::new(&live, "create-key");
    let mut key = WrappingKey::zeroed().unwrap();
    key.as_mut_bytes().fill(0x5a);
    let crypt = list_of(&[
        ("encryption", NvValue::Uint64(AES_256_GCM)),
        ("keyformat", NvValue::Uint64(KEYFORMAT_HEX)),
        ("keylocation", text("prompt")),
    ]);
    live.dev
        .create(&CreateArgs {
            name: &tree.0,
            props: Some(&crypt),
            key: Some(&key),
            ..CreateArgs::default()
        })
        .unwrap();
    assert_eq!(
        get(&tree.0, "encryption,keyformat,keystatus,encryptionroot"),
        ["aes-256-gcm", "hex", "available", tree.0.as_str()]
    );
    run("zfs", &["unload-key", &tree.0]);
    let load = |hex: &str| {
        let mut child = Command::new("zfs")
            .args(["load-key", &tree.0])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{hex}\n").as_bytes())
            .unwrap();
        child.wait().unwrap().success()
    };
    assert!(!load(&"a5".repeat(32)));
    assert!(load(&"5a".repeat(32)));
    assert_eq!(get(&tree.0, "keystatus"), ["available"]);
}

#[test]
fn a_clone_has_its_snapshot_as_origin_until_a_promote_turns_them_round() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "clone");
    filesystem(&live, &tree.0);
    let (fs, clone) = (tree.at("/fs"), tree.at("/clone"));
    filesystem(&live, &fs);
    snapshot(&live, &[&format!("{fs}@a")]);
    let user = list_of(&[("user:clone", text("yes"))]);
    live.dev
        .clone_snapshot(&CloneArgs {
            name: &clone,
            origin: &format!("{fs}@a"),
            props: Some(&user),
        })
        .unwrap();
    assert_eq!(
        get(&clone, "origin,user:clone,mounted"),
        [format!("{fs}@a").as_str(), "yes", "no"]
    );
    live.dev.promote(&clone).unwrap();
    assert_eq!(get(&fs, "origin"), [format!("{clone}@a")]);
    assert_eq!(get(&clone, "origin"), ["-"]);
}

#[test]
fn a_promote_conflict_names_the_short_name_of_the_snapshot_in_the_way() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "promote");
    filesystem(&live, &tree.0);
    let (fs, clone) = (tree.at("/fs"), tree.at("/clone"));
    filesystem(&live, &fs);
    snapshot(&live, &[&format!("{fs}@a")]);
    snapshot(&live, &[&format!("{fs}@b")]);
    live.dev
        .clone_snapshot(&CloneArgs {
            name: &clone,
            origin: &format!("{fs}@b"),
            props: None,
        })
        .unwrap();
    snapshot(&live, &[&format!("{clone}@a")]);
    let err = live.dev.promote(&clone).unwrap_err();
    assert!(
        matches!(&err, Error::PromoteConflict { snapshot } if snapshot == "a"),
        "{err:?}"
    );
    assert_eq!(get(&clone, "origin"), [format!("{fs}@b")]);
}

#[test]
fn snapshots_of_several_datasets_are_taken_together_or_not_at_all() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "snapshot");
    filesystem(&live, &tree.0);
    let child = tree.at("/child");
    filesystem(&live, &child);
    let mut user = NvList::new();
    user.push_string("user:snapped", "together").unwrap();
    live.dev
        .snapshot(&SnapshotArgs {
            snapshots: &[&tree.at("@s"), &format!("{child}@s")],
            props: Some(&user),
        })
        .unwrap();
    assert_eq!(get(&format!("{child}@s"), "user:snapped"), ["together"]);
    let err = live
        .dev
        .snapshot(&SnapshotArgs {
            snapshots: &[&tree.at("@t"), &format!("{child}@s")],
            props: None,
        })
        .unwrap_err();
    assert_eq!(failed(err), [(format!("{child}@s"), Errno::EEXIST)]);
    assert!(!exists(&tree.at("@t")));
}

#[test]
fn a_held_snapshot_stops_a_destroy_of_all_until_deferred_and_goes_once_released() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "holds");
    filesystem(&live, &tree.0);
    let (a, b) = (tree.at("@a"), tree.at("@b"));
    snapshot(&live, &[&a]);
    snapshot(&live, &[&b]);
    let skipped = live
        .dev
        .hold(&HoldArgs {
            holds: &[(&a, "keep")],
            cleanup: None,
        })
        .unwrap();
    assert!(skipped.is_empty());
    assert_eq!(holds(&a), ["keep"]);
    let both = [a.as_str(), b.as_str()];
    let err = live
        .dev
        .destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: &both,
            defer: false,
        })
        .unwrap_err();
    assert_eq!(failed(err), [(a.clone(), Errno::EBUSY)]);
    assert!(exists(&a) && exists(&b));
    live.dev
        .destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: &both,
            defer: true,
        })
        .unwrap();
    assert!(!exists(&b));
    assert_eq!(get(&a, "defer_destroy"), ["on"]);
    let skipped = live
        .dev
        .release(&ReleaseArgs {
            holds: &[(&a, &["keep"])],
        })
        .unwrap();
    assert!(skipped.is_empty());
    assert!(!exists(&a));
}

#[test]
fn a_hold_or_release_skips_what_does_not_exist_and_names_it_as_the_kernel_does() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "skipped");
    filesystem(&live, &tree.0);
    let (a, gone) = (tree.at("@a"), tree.at("@gone"));
    snapshot(&live, &[&a]);
    let skipped = live
        .dev
        .hold(&HoldArgs {
            holds: &[(&a, "keep"), (&gone, "keep")],
            cleanup: None,
        })
        .unwrap();
    assert_eq!(skipped, [gone.as_str()]);
    assert_eq!(holds(&a), ["keep"]);
    let skipped = live
        .dev
        .release(&ReleaseArgs {
            holds: &[(&a, &["keep", "never"])],
        })
        .unwrap();
    assert_eq!(skipped, [format!("{a}#never")]);
    assert!(holds(&a).is_empty());
}

#[test]
fn holds_tied_to_a_cleanup_descriptor_go_when_it_closes() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "cleanup");
    filesystem(&live, &tree.0);
    let a = tree.at("@a");
    snapshot(&live, &[&a]);
    let cleanup = live.dev.cleanup_fd().unwrap();
    live.dev
        .hold(&HoldArgs {
            holds: &[(&a, "while-open")],
            cleanup: Some(cleanup.as_fd()),
        })
        .unwrap();
    assert_eq!(holds(&a), ["while-open"]);
    drop(cleanup);
    assert!(soon(|| holds(&a).is_empty()));
}

#[test]
fn a_destroy_defers_for_a_held_snapshot_and_destroys_a_filesystem() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "destroy");
    filesystem(&live, &tree.0);
    let (child, a) = (tree.at("/child"), tree.at("@a"));
    filesystem(&live, &child);
    snapshot(&live, &[&a]);
    let cleanup = live.dev.cleanup_fd().unwrap();
    live.dev
        .hold(&HoldArgs {
            holds: &[(&a, "keep")],
            cleanup: Some(cleanup.as_fd()),
        })
        .unwrap();
    let held = live.dev.destroy(&DestroyArgs { name: &a, defer: false }).unwrap_err();
    assert_eq!(held.errno(), Some(Errno::EBUSY));
    live.dev.destroy(&DestroyArgs { name: &a, defer: true }).unwrap();
    assert_eq!(get(&a, "defer_destroy"), ["on"]);
    drop(cleanup);
    assert!(soon(|| !exists(&a)));
    live.dev
        .destroy(&DestroyArgs {
            name: &child,
            defer: false,
        })
        .unwrap();
    assert!(!exists(&child));
}

#[test]
fn a_rollback_returns_a_mounted_filesystem_to_its_latest_snapshot_and_refuses_an_older_target() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "rollback");
    filesystem(&live, &tree.0);
    run("zfs", &["mount", &tree.0]);
    let mountpoint = get(&tree.0, "mountpoint").remove(0);
    let file = |name: &str| format!("{mountpoint}/{name}");
    let present = |name: &str| {
        Command::new("test")
            .args(["-e", &file(name)])
            .status()
            .unwrap()
            .success()
    };
    run("touch", &[&file("one")]);
    snapshot(&live, &[&tree.at("@a")]);
    run("touch", &[&file("two")]);
    snapshot(&live, &[&tree.at("@b")]);
    run("touch", &[&file("three")]);
    let older = live
        .dev
        .rollback(&RollbackArgs {
            dataset: &tree.0,
            target: Some(&tree.at("@a")),
        })
        .unwrap_err();
    assert_eq!(older.errno(), Some(Errno::EEXIST));
    let target = live
        .dev
        .rollback(&RollbackArgs {
            dataset: &tree.0,
            target: None,
        })
        .unwrap();
    assert_eq!(target, tree.at("@b"));
    assert!(present("one") && present("two") && !present("three"));
    assert_eq!(get(&tree.0, "mounted"), ["yes"]);
}

#[test]
fn a_rename_moves_a_dataset_with_its_children_and_a_recursive_snapshot_rename_takes_each_descendants() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "rename");
    filesystem(&live, &tree.0);
    filesystem(&live, &tree.at("/a"));
    filesystem(&live, &tree.at("/a/b"));
    snapshot(&live, &[&tree.at("/a@s"), &tree.at("/a/b@s")]);
    live.dev
        .rename(&RenameArgs {
            from: &tree.at("/a"),
            to: &tree.at("/c"),
            ..RenameArgs::default()
        })
        .unwrap();
    assert!(!exists(&tree.at("/a")) && exists(&tree.at("/c/b@s")));
    live.dev
        .rename(&RenameArgs {
            from: &tree.at("/c@s"),
            to: &tree.at("/c@t"),
            recursive: true,
            no_unmount: false,
        })
        .unwrap();
    let snapshots = run("zfs", &["list", "-H", "-t", "snapshot", "-o", "name", "-r", &tree.0]);
    assert_eq!(
        snapshots.lines().collect::<Vec<_>>(),
        [tree.at("/c@t"), tree.at("/c/b@t")]
    );
}

#[test]
fn a_channel_program_returns_its_value_and_a_lua_error_comes_back_with_its_message() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let run_program = |program| {
        live.dev.channel_program(&ChannelProgramArgs {
            pool: &live.pool,
            program,
            arg: &NvList::new(),
            sync: false,
            instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
            memory_limit: DEFAULT_MEMORY_LIMIT,
        })
    };
    let out = run_program("return 40 + 2").unwrap();
    assert_eq!(out.get("return"), Some(&NvValue::Int64(42)));
    let err = run_program("error(\"boom\")").unwrap_err();
    let Error::ProgramFailed {
        errno: Errno::ECHRNG,
        output,
    } = &err
    else {
        panic!("{err:?}");
    };
    let message: &str = output.lookup("error").unwrap();
    assert!(
        message.starts_with("[string \"channel program\"]:1: boom\n"),
        "{message}"
    );
}

#[test]
fn log_history_lands_once_in_the_pool_of_the_last_change_on_this_thread() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let tree = Tree::new(&live, "history");
    filesystem(&live, &tree.0);
    let message = unique("history");
    live.dev.log_history(&message).unwrap();
    assert_eq!(live.dev.log_history(&message).unwrap_err().errno(), Some(Errno::EPERM));
    let history = run("zpool", &["history", &live.pool]);
    assert_eq!(history.lines().filter(|line| line.ends_with(&message)).count(), 1);
}

struct ScratchPool {
    name: String,
    dir: String,
}

impl ScratchPool {
    fn new(live: &Live) -> Self {
        let name = format!("{}_ioctl", live.pool);
        let scratch = Self {
            dir: format!("/var/tmp/{name}"),
            name,
        };
        scratch.destroy();
        run("mkdir", &["-p", &scratch.dir]);
        run("truncate", &["-s", "128M", &scratch.vdev()]);
        scratch
    }

    fn vdev(&self) -> String {
        format!("{}/d0", self.dir)
    }

    fn destroy(&self) {
        let _ = Command::new("zpool").args(["destroy", "-f", &self.name]).output();
        let _ = Command::new("rm").args(["-rf", &self.dir]).output();
    }
}

impl Drop for ScratchPool {
    fn drop(&mut self) {
        self.destroy();
    }
}

#[test]
fn a_pool_is_created_on_its_vdevs_and_its_destroy_logs_the_message_even_when_refused() {
    let Some(live) = live() else { return };
    if !as_root() {
        return;
    }
    let pool = ScratchPool::new(&live);
    let props = list_of(&[
        ("cachefile", text("none")),
        ("altroot", text(&format!("{}/root", pool.dir))),
    ]);
    live.dev
        .pool_create(&PoolCreateArgs {
            name: &pool.name,
            config: &file_vdev_root(&pool.vdev()),
            props: Some(&props),
            key: None,
        })
        .unwrap();
    assert_eq!(
        run("zpool", &["list", "-H", "-o", "health", &pool.name]).trim(),
        "ONLINE"
    );
    assert_eq!(get(&pool.name, "mounted"), ["no"]);
    run("zfs", &["mount", &pool.name]);
    let message = unique("destroy");
    let busy = live
        .dev
        .pool_destroy(&PoolDestroyArgs {
            pool: &pool.name,
            history: Some(&message),
        })
        .unwrap_err();
    assert_eq!(busy.errno(), Some(Errno::EBUSY));
    let history = run("zpool", &["history", &pool.name]);
    assert!(history.lines().any(|line| line.ends_with(&message)), "{history}");
    run("zfs", &["unmount", &pool.name]);
    live.dev
        .pool_destroy(&PoolDestroyArgs {
            pool: &pool.name,
            history: None,
        })
        .unwrap();
    assert!(
        !Command::new("zpool")
            .args(["list", &pool.name])
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn an_encrypted_pool_s_root_dataset_is_made_with_the_properties_and_key_given_for_it() {
    let Some(live) = live() else { return };
    if !as_root() || !secret_memory() {
        return;
    }
    let pool = ScratchPool::new(&live);
    let mut key = WrappingKey::zeroed().unwrap();
    key.as_mut_bytes().fill(0x5a);
    let root = list_of(&[
        ("encryption", NvValue::Uint64(AES_256_GCM)),
        ("keyformat", NvValue::Uint64(KEYFORMAT_HEX)),
        ("keylocation", text("prompt")),
    ]);
    let pool_props = list_of(&[
        ("cachefile", text("none")),
        ("altroot", text(&format!("{}/root", pool.dir))),
        ("feature@encryption", NvValue::Uint64(0)),
        (ROOT_DATASET_PROPS, NvValue::Nvlist(root)),
    ]);
    live.dev
        .pool_create(&PoolCreateArgs {
            name: &pool.name,
            config: &file_vdev_root(&pool.vdev()),
            props: Some(&pool_props),
            key: Some(&key),
        })
        .unwrap();
    assert_eq!(
        get(&pool.name, "encryption,keyformat,keystatus,encryptionroot"),
        ["aes-256-gcm", "hex", "available", pool.name.as_str()]
    );
}

#[test]
fn every_changing_call_is_refused_to_another_user_and_changes_nothing() {
    let Some(live) = live() else { return };
    if !as_user() {
        return;
    }
    let list = || {
        run(
            "zfs",
            &["list", "-H", "-t", "all", "-o", "name,userrefs", "-r", &live.pool],
        )
    };
    let before = list();
    let pool = &live.pool;
    let (fs, snapshot, clone) = (
        format!("{pool}/fs"),
        format!("{pool}/fs@first"),
        format!("{pool}/clone"),
    );
    let held = format!("{pool}/space@s2");
    let new = format!("{fs}/new");
    let eperm = |what: &str, result: Result<(), Error>| {
        assert_eq!(result.map_err(|e| e.errno()), Err(Some(Errno::EPERM)), "{what}");
    };
    eperm(
        "create",
        live.dev.create(&CreateArgs {
            name: &new,
            ..CreateArgs::default()
        }),
    );
    eperm(
        "clone",
        live.dev.clone_snapshot(&CloneArgs {
            name: &new,
            origin: &snapshot,
            props: None,
        }),
    );
    eperm(
        "destroy",
        live.dev.destroy(&DestroyArgs {
            name: &snapshot,
            defer: false,
        }),
    );
    eperm(
        "rename",
        live.dev.rename(&RenameArgs {
            from: &snapshot,
            to: &format!("{fs}@renamed"),
            ..RenameArgs::default()
        }),
    );
    eperm("promote", live.dev.promote(&clone));
    eperm(
        "snapshot",
        live.dev.snapshot(&SnapshotArgs {
            snapshots: &[&format!("{fs}@new")],
            props: None,
        }),
    );
    eperm(
        "destroy snapshots",
        live.dev.destroy_snapshots(&DestroySnapshotsArgs {
            snapshots: &[&snapshot],
            defer: false,
        }),
    );
    eperm(
        "hold",
        live.dev
            .hold(&HoldArgs {
                holds: &[(&snapshot, "nobody")],
                cleanup: None,
            })
            .map(drop),
    );
    eperm(
        "release",
        live.dev
            .release(&ReleaseArgs {
                holds: &[(&held, &["keep"])],
            })
            .map(drop),
    );
    eperm(
        "rollback",
        live.dev
            .rollback(&RollbackArgs {
                dataset: &fs,
                target: None,
            })
            .map(drop),
    );
    eperm(
        "channel program",
        live.dev
            .channel_program(&ChannelProgramArgs {
                pool,
                program: "return 1",
                arg: &NvList::new(),
                sync: false,
                instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
                memory_limit: DEFAULT_MEMORY_LIMIT,
            })
            .map(drop),
    );
    eperm("log history", live.dev.log_history("nobody"));
    eperm(
        "pool create",
        live.dev.pool_create(&PoolCreateArgs {
            name: &format!("{pool}_nobody"),
            config: &file_vdev_root("/nonexistent"),
            props: None,
            key: None,
        }),
    );
    let destroy = PoolDestroyArgs {
        pool,
        history: Some("nobody"),
    };
    eperm("pool destroy", live.dev.pool_destroy(&destroy));
    let (reader, writer) = std::io::pipe().unwrap();
    eperm(
        "send",
        live.dev.send(&SendArgs {
            snapshot: &snapshot,
            from: None,
            fd: writer.as_fd(),
            flags: SendFlags::empty(),
            resume: None,
            redaction_bookmark: None,
        }),
    );
    eperm(
        "receive",
        live.dev
            .receive(&RecvArgs {
                name: &fs,
                snapshot: &format!("{new}@nobody"),
                begin_record: &[0; REPLAY_RECORD_LEN],
                fd: reader.as_fd(),
                props: None,
                local_props: None,
                origin: None,
                force: false,
                heal: false,
                resumable: false,
                key: None,
            })
            .map(drop),
    );
    assert_eq!(list(), before);
}
