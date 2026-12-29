// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use super::*;
use crate::testing::{enum_body, fake, file_vdev_root, flags, name, zfs_define, zfs_source};

#[derive(Debug, PartialEq)]
struct Sent {
    ioc: Ioc,
    pool: String,
    guid: u64,
    cookie: u64,
    obj: u64,
    simple: u8,
    flags: u32,
    config: Option<NvList>,
}

fn sent(ioc: Ioc, guid: u64, cookie: u64, obj: u64, simple: u8, flags: u32, config: Option<NvList>) -> Sent {
    Sent {
        ioc,
        pool: "tank".to_owned(),
        guid,
        cookie,
        obj,
        simple,
        flags,
        config,
    }
}

fn recording(state: u64) -> (ZfsDevice, Arc<Mutex<Vec<Sent>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&log);
    let dev = fake(move |ioc, cmd, src, _| {
        let config = (cmd.zc_nvlist_conf != 0).then(|| {
            assert_eq!(cmd.zc_nvlist_conf, src.as_ptr() as u64);
            assert_eq!(cmd.zc_nvlist_conf_size, src.len() as u64);
            assert_eq!((cmd.zc_nvlist_src, cmd.zc_nvlist_src_size), (0, 0));
            NvList::unpack(src).unwrap()
        });
        seen.lock().unwrap().push(Sent {
            ioc,
            pool: name(cmd),
            guid: cmd.zc_guid,
            cookie: cmd.zc_cookie,
            obj: cmd.zc_obj,
            simple: cmd.zc_simple,
            flags: flags(cmd),
            config,
        });
        if ioc == Ioc::VdevSetState {
            cmd.zc_cookie = state;
        }
        Ok(())
    });
    (dev, log)
}

#[test]
fn each_vdev_command_puts_its_arguments_where_its_kernel_handler_reads_them() {
    let (dev, log) = recording(0);
    let pool = "tank";
    for check_ashift in [true, false] {
        dev.vdev_add(&VdevAddArgs {
            pool,
            config: &file_vdev_root("/a"),
            check_ashift,
        })
        .unwrap();
    }
    for (replacing, rebuild) in [(false, false), (true, false), (false, true), (true, true)] {
        dev.vdev_attach(&VdevAttachArgs {
            pool,
            guid: 11,
            config: &file_vdev_root("/b"),
            replacing,
            rebuild,
        })
        .unwrap();
    }
    dev.vdev_detach(pool, 12).unwrap();
    dev.vdev_remove(pool, 13).unwrap();
    dev.vdev_remove_cancel(pool).unwrap();
    dev.vdev_online(&VdevOnlineArgs {
        pool,
        guid: 14,
        flags: 0x8,
    })
    .unwrap();
    for (guid, temporary) in [(15, false), (16, true)] {
        dev.vdev_offline(&VdevOfflineArgs { pool, guid, temporary }).unwrap();
    }
    let a = || Some(file_vdev_root("/a"));
    let b = || Some(file_vdev_root("/b"));
    assert_eq!(
        *log.lock().unwrap(),
        [
            sent(Ioc::VdevAdd, 0, 0, 0, 0, 1, a()),
            sent(Ioc::VdevAdd, 0, 0, 0, 0, 0, a()),
            sent(Ioc::VdevAttach, 11, 0, 0, 0, 0, b()),
            sent(Ioc::VdevAttach, 11, 1, 0, 0, 0, b()),
            sent(Ioc::VdevAttach, 11, 0, 0, 1, 0, b()),
            sent(Ioc::VdevAttach, 11, 1, 0, 1, 0, b()),
            sent(Ioc::VdevDetach, 12, 0, 0, 0, 0, None),
            sent(Ioc::VdevRemove, 13, 0, 0, 0, 0, None),
            sent(Ioc::VdevRemove, 0, 1, 0, 0, 0, None),
            sent(Ioc::VdevSetState, 14, VDEV_STATE_ONLINE, 0x8, 0, 0, None),
            sent(Ioc::VdevSetState, 15, VDEV_STATE_OFFLINE, 0, 0, 0, None),
            sent(
                Ioc::VdevSetState,
                16,
                VDEV_STATE_OFFLINE,
                ZFS_OFFLINE_TEMPORARY,
                0,
                0,
                None
            ),
        ]
    );
}

#[test]
fn an_online_returns_the_state_the_kernel_copies_back_in_zc_cookie() {
    let (dev, _) = recording(6);
    let online = VdevOnlineArgs {
        pool: "tank",
        guid: 1,
        flags: 0,
    };
    let state = dev.vdev_online(&online).unwrap();
    assert_eq!(state, 6);
}

#[test]
fn the_states_and_flag_sent_are_the_ones_the_zfs_tree_numbers() {
    let (Some(header), Some(temporary)) = (zfs_source("include/sys/fs/zfs.h"), zfs_define("ZFS_OFFLINE_TEMPORARY"))
    else {
        return;
    };
    let states: Vec<&str> = enum_body(&header, "typedef enum vdev_state {", "} vdev_state_t;")
        .lines()
        .map(|line| line.trim().split([',', ' ', '\t']).next().unwrap())
        .filter(|name| name.starts_with("VDEV_STATE_"))
        .collect();
    assert_eq!(states.first(), Some(&"VDEV_STATE_UNKNOWN"));
    let number = |name| states.iter().position(|state| *state == name).unwrap() as u64;
    assert_eq!(
        (VDEV_STATE_ONLINE, VDEV_STATE_OFFLINE),
        (number("VDEV_STATE_HEALTHY"), number("VDEV_STATE_OFFLINE"))
    );
    assert_eq!(format!("{ZFS_OFFLINE_TEMPORARY:#x}"), temporary);
}
