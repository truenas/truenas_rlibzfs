// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use super::*;
use crate::testing::{fake, name};

#[test]
fn a_deferred_destroy_sets_zc_defer_destroy_and_a_plain_one_leaves_it_clear() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, src, _| {
        assert!(src.is_empty());
        seen.lock().unwrap().push((ioc, name(cmd), cmd.defer_destroy()));
        Ok(())
    });
    for defer in [false, true] {
        dev.destroy(&DestroyArgs {
            name: "tank/fs@snap",
            defer,
        })
        .unwrap();
    }
    assert_eq!(
        *sent.lock().unwrap(),
        [
            (Ioc::Destroy, "tank/fs@snap".to_owned(), 0),
            (Ioc::Destroy, "tank/fs@snap".to_owned(), 1)
        ]
    );
}
