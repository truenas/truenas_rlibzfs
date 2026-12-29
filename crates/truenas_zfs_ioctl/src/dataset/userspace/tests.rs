// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use super::*;
use crate::testing::{enum_body, fake, name, value, zfs_source};

fn record(domain: &str, rid: u32, space: u64) -> [u8; USERACCT_LEN] {
    let mut record = [0; USERACCT_LEN];
    record[..domain.len()].copy_from_slice(domain.as_bytes());
    record[DOMAIN_LEN..DOMAIN_LEN + 4].copy_from_slice(&rid.to_ne_bytes());
    record[DOMAIN_LEN + 4..DOMAIN_LEN + 8].fill(0xee);
    record[DOMAIN_LEN + 8..].copy_from_slice(&space.to_ne_bytes());
    record
}

#[test]
fn a_batch_is_read_from_the_records_the_kernel_copies_out_and_goes_on_from_the_cookie_it_returns() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    let dev = fake(move |ioc, cmd, _, dst| {
        log.lock()
            .unwrap()
            .push((ioc, name(cmd), cmd.zc_objset_type, cmd.zc_cookie, dst.len()));
        let records = [record("", 1000, 4096), record("S-1-5-21-1-2-3", 512, 1 << 40)];
        for (slot, record) in dst.as_chunks_mut::<USERACCT_LEN>().0.iter_mut().zip(&records) {
            slot.copy_from_slice(record);
        }
        cmd.zc_nvlist_dst_size = (records.len() * USERACCT_LEN) as u64;
        cmd.zc_cookie = 77;
        Ok(())
    });
    let batch = dev
        .userspace(&UserspaceArgs {
            name: "tank/fs",
            quota_type: 2,
            cookie: 5,
        })
        .unwrap();
    let accounts = vec![
        UserAccount {
            domain: String::new(),
            rid: 1000,
            space: 4096,
        },
        UserAccount {
            domain: "S-1-5-21-1-2-3".into(),
            rid: 512,
            space: 1 << 40,
        },
    ];
    assert_eq!(batch, UserspaceBatch { accounts, cookie: 77 });
    assert_eq!(
        *seen.lock().unwrap(),
        [(Ioc::UserspaceMany, "tank/fs".to_owned(), 2, 5, BATCH * USERACCT_LEN)]
    );
}

#[test]
fn a_batch_the_kernel_reports_past_the_buffer_or_inside_a_record_is_refused() {
    for filled in [USERACCT_LEN + 1, (BATCH + 1) * USERACCT_LEN] {
        let dev = fake(move |_, cmd, _, _| {
            cmd.zc_nvlist_dst_size = filled as u64;
            Ok(())
        });
        let err = dev
            .userspace(&UserspaceArgs {
                name: "tank/fs",
                quota_type: 0,
                cookie: 0,
            })
            .unwrap_err();
        assert!(
            matches!(
                err,
                Error::BadReply {
                    ioc: Ioc::UserspaceMany,
                    ..
                }
            ),
            "{err:?}"
        );
    }
}

#[test]
fn one_figure_is_asked_for_by_type_domain_and_id_and_comes_back_in_the_cookie() {
    let dev = fake(|ioc, cmd, _, _| {
        assert_eq!(ioc, Ioc::UserspaceOne);
        assert_eq!(name(cmd), "tank/fs");
        assert_eq!(value(cmd), "S-1-5-21-1-2-3");
        assert_eq!((cmd.zc_objset_type, cmd.zc_guid), (3, 512));
        cmd.zc_cookie = 1 << 40;
        Ok(())
    });
    let args = UserspaceOneArgs {
        name: "tank/fs",
        quota_type: 3,
        domain: "S-1-5-21-1-2-3",
        rid: 512,
    };
    assert_eq!(dev.userspace_one(&args).unwrap(), 1 << 40);
}

#[test]
fn a_user_account_record_has_the_fields_of_the_zfs_tree_in_its_order() {
    let Some(header) = zfs_source("include/sys/zfs_ioctl.h") else {
        return;
    };
    let body = enum_body(&header, "typedef struct zfs_useracct {", "} zfs_useracct_t;");
    let fields: Vec<&str> = body.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    assert_eq!(
        fields,
        [
            "char zu_domain[256];",
            "uid_t zu_rid;",
            "uint32_t zu_pad;",
            "uint64_t zu_space;"
        ]
    );
    assert_eq!(USERACCT_LEN, DOMAIN_LEN + 4 + 4 + 8);
}
