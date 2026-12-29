// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;

#[test]
fn json_escapes_as_nvlist_print_json_does_drops_what_is_past_the_basic_plane_and_prints_numbers_bare() {
    let pairs = [
        ("user:q", Json::Text("a\"b\\c\nd\re\tf\u{8}g\u{c}h".to_owned())),
        ("user:u", Json::Text("\u{1}é\u{7f}\u{1f600}x".to_owned())),
        ("pbkdf2iters", Json::Number(1_300_000)),
    ];
    assert_eq!(
        json_object(pairs),
        r#"{"user:q":"a\"b\\c\nd\re\tf\bg\fh","user:u":"\u0001\u00e9"#.to_owned()
            + "\u{7f}"
            + r#"x","pbkdf2iters":1300000}"#
    );
    assert_eq!(json_object([]), "{}");
}

#[test]
fn a_long_line_is_cut_to_4095_bytes_at_a_character() {
    let long = "é".repeat(3000);
    for (prefix, len) in [("p: ", 4095), ("p:", 4094)] {
        let line = line(prefix, &long);
        assert_eq!(line.len(), len);
        assert!(line.ends_with('é'));
    }
    assert_eq!(line("p: ", "short"), "p: short");
}

#[test]
fn a_history_prefix_no_line_could_carry_to_the_kernel_is_refused_when_the_handle_is_made() {
    let device = || truenas_zfs_ioctl::testing::fake(|_, _, _, _| Ok(()));
    let made = |history_prefix| crate::Zfs::from_device(device(), &crate::OpenArgs { history_prefix });
    let Err(crate::Error::Ioctl(truenas_zfs_ioctl::Error::BadName(prefix))) = made(Some("p\0: ")) else {
        panic!("made");
    };
    assert_eq!(prefix, "p\0: ");
    assert_eq!(made(Some("p: ")).unwrap().history_prefix(), Some("p: "));
    assert_eq!(made(None).unwrap().history_prefix(), None);
}
