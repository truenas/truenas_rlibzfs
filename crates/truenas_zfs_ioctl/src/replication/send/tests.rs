// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::os::fd::AsFd;

use super::*;
use crate::testing::{Sent, assert_fits_kernel_table, fake, list_of, name, put_nvlist, recording, text};

fn kernel(out: NvList) -> (ZfsDevice, Sent) {
    recording(move |_, cmd, dst| put_nvlist(cmd, dst, &out))
}

#[test]
fn a_send_and_an_estimate_send_each_flag_and_their_start_under_the_names_their_ioctls_read() {
    let mut space = NvList::new();
    space.push("space", 4096u64).unwrap();
    let (dev, sent) = kernel(space);
    let (_reader, writer) = std::io::pipe().unwrap();
    let fd = writer.as_fd();
    let raw = std::os::fd::AsRawFd::as_raw_fd(&fd);
    let resume = Some(ResumePoint {
        object: 7,
        offset: 1 << 20,
    });
    dev.send(&SendArgs {
        snapshot: "tank/fs@b",
        from: Some("tank/fs#a"),
        fd,
        flags: SendFlags::all(),
        resume,
        redaction_bookmark: Some("tank/fs#r"),
    })
    .unwrap();
    dev.send(&SendArgs {
        snapshot: "tank/fs@b",
        from: None,
        fd,
        flags: SendFlags::EMBED_DATA,
        resume: None,
        redaction_bookmark: None,
    })
    .unwrap();
    let estimate = dev
        .send_space(&SendSpaceArgs {
            snapshot: "tank/fs@b",
            from: Some("tank/fs@a"),
            flags: SendFlags::LARGE_BLOCK | SendFlags::COMPRESS | SendFlags::RAW,
            resume,
            resumed_bytes: Some(512),
            redaction_bookmark: Some("tank/fs#r"),
            fd: Some(fd),
        })
        .unwrap();
    assert_eq!(estimate, 4096);
    dev.send_space(&SendSpaceArgs {
        snapshot: "tank/fs@b",
        ..SendSpaceArgs::default()
    })
    .unwrap();
    let flag = |name| (name, NvValue::Boolean);
    let expected = [
        (
            Ioc::SendNew,
            list_of(&[
                ("fd", NvValue::Int32(raw)),
                ("fromsnap", text("tank/fs#a")),
                flag("largeblockok"),
                flag("embedok"),
                flag("compressok"),
                flag("rawok"),
                flag("savedok"),
                ("resume_object", NvValue::Uint64(7)),
                ("resume_offset", NvValue::Uint64(1 << 20)),
                ("redactbook", text("tank/fs#r")),
            ]),
        ),
        (Ioc::SendNew, list_of(&[("fd", NvValue::Int32(raw)), flag("embedok")])),
        (
            Ioc::SendSpace,
            list_of(&[
                ("from", text("tank/fs@a")),
                flag("largeblockok"),
                flag("compressok"),
                flag("rawok"),
                ("resume_object", NvValue::Uint64(7)),
                ("resume_offset", NvValue::Uint64(1 << 20)),
                ("bytes", NvValue::Uint64(512)),
                ("redactbook", text("tank/fs#r")),
                ("fd", NvValue::Int32(raw)),
            ]),
        ),
        (Ioc::SendSpace, NvList::new()),
    ];
    let sent = sent.lock().unwrap();
    let ours: Vec<(Ioc, NvList)> = sent.iter().map(|(ioc, _, list)| (*ioc, list.clone())).collect();
    assert_eq!(ours, expected);
    assert!(sent.iter().all(|(_, name, _)| name == "tank/fs@b"));
    for (ioc, list) in &ours {
        assert_fits_kernel_table(*ioc, list);
    }
}

#[test]
fn an_estimate_whose_reply_lacks_space_is_a_bad_reply_not_an_empty_stream() {
    let (dev, _) = kernel(NvList::new());
    let err = dev
        .send_space(&SendSpaceArgs {
            snapshot: "tank/fs@b",
            ..SendSpaceArgs::default()
        })
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::BadReply {
                ioc: Ioc::SendSpace,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn send_progress_names_the_snapshot_and_descriptor_and_reads_bytes_from_the_cookie_and_blocks_from_the_objset_type() {
    let (_reader, writer) = std::io::pipe().unwrap();
    let fd = writer.as_fd();
    let raw = u64::try_from(fd.as_raw_fd()).unwrap();
    let dev = fake(move |ioc, cmd, src, _| {
        assert_eq!(
            (ioc, name(cmd).as_str(), cmd.zc_cookie),
            (Ioc::SendProgress, "tank/fs@b", raw)
        );
        assert!(src.is_empty());
        cmd.zc_cookie = 1 << 33;
        cmd.zc_objset_type = 9;
        Ok(())
    });
    let progress = dev.send_progress("tank/fs@b", fd.as_raw_fd()).unwrap();
    assert_eq!(
        progress,
        SendProgress {
            bytes: 1 << 33,
            blocks: 9
        }
    );
}
