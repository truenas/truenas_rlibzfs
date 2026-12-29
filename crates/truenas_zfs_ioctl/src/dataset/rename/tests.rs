// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::{Arc, Mutex};

use super::*;
use crate::testing::{fake, name, value};

#[test]
fn a_rename_sends_the_new_name_in_zc_value_and_its_flags_in_zc_cookie() {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, _, _| {
        seen.lock().unwrap().push((ioc, name(cmd), value(cmd), cmd.zc_cookie));
        Ok(())
    });
    for (recursive, no_unmount, cookie) in [(false, false, 0), (true, false, 1), (false, true, 2), (true, true, 3)] {
        dev.rename(&RenameArgs {
            from: "tank/fs@a",
            to: "tank/fs@b",
            recursive,
            no_unmount,
        })
        .unwrap();
        let sent = sent.lock().unwrap().pop().unwrap();
        assert_eq!(
            sent,
            (Ioc::Rename, "tank/fs@a".to_owned(), "tank/fs@b".to_owned(), cookie)
        );
    }
}

#[test]
fn a_promote_conflict_names_the_snapshot_the_kernel_put_in_zc_string() {
    let dev = fake(|ioc, cmd, _, _| {
        assert_eq!((ioc, name(cmd).as_str()), (Ioc::Promote, "tank/clone"));
        cmd.zc_string[..4].copy_from_slice(b"snap");
        Err(Errno::EEXIST)
    });
    let err = dev.promote("tank/clone").unwrap_err();
    assert!(
        matches!(&err, Error::PromoteConflict { snapshot } if snapshot == "snap"),
        "{err:?}"
    );
    assert_eq!(err.errno(), Some(Errno::EEXIST));
    let unnamed = fake(|_, _, _, _| Err(Errno::EEXIST));
    assert!(matches!(
        unnamed.promote("tank/clone"),
        Err(Error::Failed {
            errno: Errno::EEXIST,
            ..
        })
    ));
}
