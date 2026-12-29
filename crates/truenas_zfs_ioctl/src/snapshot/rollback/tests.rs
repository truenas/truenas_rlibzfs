// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::testing::{put_nvlist, recording};

#[test]
fn a_rollback_names_a_target_only_when_given_and_returns_the_one_the_kernel_names() {
    let (dev, sent) = recording(|_, cmd, dst| {
        let mut out = NvList::new();
        out.push_string("target", "tank/fs@latest").unwrap();
        put_nvlist(cmd, dst, &out)
    });
    for target in [None, Some("tank/fs@latest")] {
        let args = RollbackArgs {
            dataset: "tank/fs",
            target,
        };
        assert_eq!(dev.rollback(&args).unwrap(), "tank/fs@latest");
        let (ioc, dataset, list) = sent.lock().unwrap().pop().unwrap();
        assert_eq!((ioc, dataset.as_str()), (Ioc::Rollback, "tank/fs"));
        assert_eq!(list.lookup::<&str>("target").ok(), target);
    }
}
