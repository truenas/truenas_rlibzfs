// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_zfs_ioctl::testing::{BOOKMARK_SIZE, name};
use truenas_zfs_ioctl::{Errno, Ioc};

use super::*;

fn pool(bookmarks: Vec<[u64; 4]>) -> Zfs {
    Zfs::fake(move |ioc, cmd, _, dst| {
        assert_eq!(ioc, Ioc::ErrorLog);
        let mut count = cmd.zc_nvlist_dst_size as usize;
        for bookmark in &bookmarks {
            if count == 0 {
                return Err(Errno::ENOMEM);
            }
            count -= 1;
            for (i, word) in bookmark.iter().enumerate() {
                let at = count * BOOKMARK_SIZE + i * 8;
                dst[at..at + 8].copy_from_slice(&word.to_ne_bytes());
            }
        }
        cmd.zc_nvlist_dst_size = count as u64;
        Ok(())
    })
}

#[test]
fn the_blocks_of_an_object_are_one_entry_and_entries_go_in_numeric_order() {
    let zfs = pool(vec![
        [0x100, 5, 0, 1],
        [1, 5, 0, 2],
        [0x100, 5, 0, 3],
        [1, 2, 1, 0],
        [0, 9, 0, 0],
    ]);
    let got = zfs.error_log("tank").unwrap();
    let want = [(0, 9), (1, 2), (1, 5), (0x100, 5)].map(|(d, o)| ErrorEntry::new(d, o));
    assert_eq!(got, want);
}

#[test]
fn an_error_path_shows_numbers_for_what_has_no_name() {
    let zfs = Zfs::fake(|ioc, cmd, _, _| {
        let found: &[u8] = match (ioc, cmd.zc_obj) {
            (Ioc::DsobjToDsname, 7) => b"tank/fs",
            (Ioc::ObjToPath, 10) => {
                assert_eq!(name(cmd), "tank/fs");
                b"/dir/file"
            }
            _ => return Err(Errno::ENOENT),
        };
        cmd.zc_value[..found.len()].copy_from_slice(found);
        Ok(())
    });
    let got: Vec<OsString> = [(0, 0x1b), (0x45, 3), (7, 9), (7, 10)]
        .into_iter()
        .map(|(d, o)| zfs.error_entry_path("tank", ErrorEntry::new(d, o)).unwrap())
        .collect();
    assert_eq!(
        got,
        [
            "<metadata>:<0x1b>",
            "<0x45>:<0x3>",
            "tank/fs:<0x9>",
            "tank/fs:/dir/file"
        ]
    );
}
