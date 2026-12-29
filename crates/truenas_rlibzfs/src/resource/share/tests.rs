// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;

pub(crate) const CASES: &[(&str, bool, bool)] = &[
    ("on", true, true),
    ("off", true, true),
    ("", false, false),
    ("rw", true, false),
    ("rw,no_root_squash,sync", true, false),
    ("ro=@192.168.0.0/16:*.example.org,async", true, false),
    ("rw=[::1]", true, false),
    ("rw=[::1]/64:host", true, false),
    ("rw=[::1]:[fe80::1]/10", true, false),
    ("rw=[::1", false, false),
    ("rw=[::1]x", false, false),
    ("rw=", true, false),
    ("rw=a:b:", true, false),
    ("sec=krb5,anon=0,root_mapping=0,nosub", true, false),
    ("crossmnt=1,fsid=7", true, false),
    ("rw,,sync", true, false),
    (",", true, false),
    ("no_such_option", false, false),
    ("RW", false, false),
    ("rw\n", false, false),
    ("name=share", false, false),
];

#[test]
fn a_share_value_is_taken_as_libshare_takes_it_for_nfs_and_for_smb_on_linux() {
    for &(value, nfs, smb) in CASES {
        assert_eq!(
            (share_value_valid(value, false), share_value_valid(value, true)),
            (nfs, smb),
            "{value:?}"
        );
    }
}
