// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ptr;

use truenas_rlibzfs::{Errno, KeyFormat, NewEncryption, NewKeySource};

use super::*;
use crate::error::rlibzfs_code;
use crate::key::rlibzfs_key_format;
use crate::testing::{errno, kernel, last, refusal, same, slice, text, texts, zeroed};

const COMPRESSION: rlibzfs_new_prop = rlibzfs_new_prop {
    name: c"compression".as_ptr(),
    text: c"zstd".as_ptr(),
    number: 0,
};

fn key_file() -> rlibzfs_new_encryption {
    rlibzfs_new_encryption {
        format: MaybeUninit::new(rlibzfs_key_format::RLIBZFS_KEY_FORMAT_HEX),
        location: c"file:///key".as_ptr(),
        ..zeroed()
    }
}

const RUST_KEY: NewKeySource<'_> = NewKeySource::Location("file:///key");

#[test]
fn a_receive_has_the_options_properties_and_key_that_c_gives() {
    let exclude = c"mountpoint".as_ptr();
    let key: NewKey<'_> = unsafe { key_file().take() }.unwrap();
    let c = rlibzfs_receive_args {
        target: c"tank/b".as_ptr(),
        origin: c"tank/a@1".as_ptr(),
        props: &COMPRESSION,
        num_props: 1,
        exclude: &exclude,
        num_exclude: 1,
        ..zeroed()
    };
    let input = unsafe { std::os::fd::BorrowedFd::borrow_raw(0) };
    let mut rust = ReceiveArgs::new("tank/b", input);
    rust.origin = Some("tank/a@1");
    rust.encryption = Some(NewEncryption::new(KeyFormat::Hex, RUST_KEY));
    rust.set("compression", "zstd").unwrap().exclude("mountpoint").unwrap();
    for at in 0..3 {
        let flag = |i| MaybeUninit::new(i == at);
        let c = rlibzfs_receive_args {
            force: flag(0),
            resumable: flag(1),
            no_mount: flag(2),
            ..c
        };
        (rust.force, rust.resumable, rust.mount) = (at == 0, at == 1, at != 2);
        same(unsafe { receiving(c, Some(&key)) }.unwrap(), &rust);
    }
}

#[test]
fn a_property_that_is_both_set_and_left_out_is_refused() {
    let exclude = [c"mountpoint".as_ptr(), c"compression".as_ptr()];
    let receive = rlibzfs_receive_args {
        target: c"tank/b".as_ptr(),
        props: &COMPRESSION,
        num_props: 1,
        exclude: exclude.as_ptr(),
        num_exclude: 2,
        ..zeroed()
    };
    let stream = stream();
    let replicate = rlibzfs_local_replicate_args {
        stream: &stream,
        target: receive.target,
        props: receive.props,
        num_props: 1,
        exclude: receive.exclude,
        num_exclude: 2,
        ..zeroed()
    };
    let why = "exclude has compression, which is in props too";
    assert_eq!(refusal(unsafe { receiving(receive, None) }), why);
    assert_eq!(refusal(unsafe { replicating(replicate, None) }), why);
}

fn stream() -> rlibzfs_send_stream {
    rlibzfs_send_stream {
        snapshot: c"tank/a@1".as_ptr(),
        ..zeroed()
    }
}

#[test]
fn a_replication_has_the_options_properties_and_key_that_c_gives() {
    let exclude = c"mountpoint".as_ptr();
    let key: NewKey<'_> = unsafe { key_file().take() }.unwrap();
    let stream = stream();
    let progress = unsafe { rlibzfs_new_send_progress() };
    let cancel = unsafe { rlibzfs_new_replication_cancel() };
    let c = rlibzfs_local_replicate_args {
        stream: &stream,
        target: c"tank/b".as_ptr(),
        origin: c"tank/a@1".as_ptr(),
        props: &COMPRESSION,
        num_props: 1,
        exclude: &exclude,
        num_exclude: 1,
        progress,
        cancel,
        pipe_size: 65536,
        ..zeroed()
    };
    let send = SendStream {
        snapshot: "tank/a@1",
        ..SendStream::default()
    };
    let mut rust = LocalReplicateArgs::new(LocalStream::New(send), "tank/b");
    rust.origin = Some("tank/a@1");
    rust.encryption = Some(NewEncryption::new(KeyFormat::Hex, RUST_KEY));
    rust.progress = Some(unsafe { &(*progress).progress });
    rust.cancel = Some(unsafe { &(*cancel).cancel });
    rust.pipe_size = Some(65536);
    rust.set("compression", "zstd").unwrap().exclude("mountpoint").unwrap();
    for at in 0..3 {
        let flag = |i| MaybeUninit::new(i == at);
        let c = rlibzfs_local_replicate_args {
            force: flag(0),
            resumable: flag(1),
            no_mount: flag(2),
            ..c
        };
        (rust.force, rust.resumable, rust.mount) = (at == 0, at == 1, at != 2);
        same(unsafe { replicating(c, Some(&key)) }.unwrap(), &rust);
    }
    unsafe {
        crate::block::rlibzfs_free(progress.cast());
        crate::block::rlibzfs_free(cancel.cast());
    }
}

#[test]
fn a_replication_is_of_one_stream_and_can_be_resumed_when_that_is_resumed() {
    let stream = stream();
    let resumed = rlibzfs_resume_stream {
        token: c"1-2-3".as_ptr(),
        raw: MaybeUninit::new(true),
        ..zeroed()
    };
    let args = |stream, resumed| {
        let args = rlibzfs_local_replicate_args {
            stream,
            resumed,
            target: c"tank/b".as_ptr(),
            ..zeroed()
        };
        unsafe { replicating(args, None) }
    };
    let rust = ResumeStream {
        token: "1-2-3",
        raw: true,
        ..ResumeStream::default()
    };
    let expected = LocalReplicateArgs::new(LocalStream::Resumed(rust), "tank/b");
    assert!(expected.resumable);
    same(args(ptr::null(), &resumed).unwrap(), expected);
    assert!(!args(&stream, ptr::null()).unwrap().resumable);
    assert_eq!(
        refusal(args(ptr::null(), ptr::null())),
        "stream is not given, and resumed is not either"
    );
    assert_eq!(refusal(args(&stream, &resumed)), "resumed is given as well as stream");
    let nameless = rlibzfs_send_stream {
        snapshot: ptr::null(),
        ..stream
    };
    assert_eq!(refusal(args(&nameless, ptr::null())), "stream.snapshot is not given");
}

#[test]
fn a_replication_that_was_stopped_before_it_started_sends_nothing() {
    let zfs = kernel(|ioc, _, _, _| panic!("{ioc}"));
    let cancel = unsafe { rlibzfs_new_replication_cancel() };
    assert_eq!(unsafe { rlibzfs_cancel_replication(cancel) }, 0);
    let stream = stream();
    let args = rlibzfs_local_replicate_args {
        stream: &stream,
        target: c"tank/b".as_ptr(),
        cancel,
        ..zeroed()
    };
    let mut summary = ptr::dangling_mut();
    let replicated = unsafe { rlibzfs_local_replicate(&raw const zfs, &raw const args, &raw mut summary) };
    assert_eq!(replicated, -1);
    assert_eq!(last().code, rlibzfs_code::RLIBZFS_E_REPLICATION_CANCELLED);
    assert!(summary.is_null());
    unsafe { crate::block::rlibzfs_free(cancel.cast()) };
}

#[test]
fn a_send_that_has_not_started_has_no_status_and_no_error() {
    let zfs = kernel(|ioc, _, _, _| panic!("{ioc}"));
    let progress = unsafe { rlibzfs_new_send_progress() };
    assert!(unsafe { rlibzfs_send_status(&raw const zfs, progress) }.is_null());
    assert_eq!(errno(), 0);
    assert!(unsafe { rlibzfs_send_status(&raw const zfs, ptr::null()) }.is_null());
    assert_eq!(text(last().text), Some("argument progress is not given"));
    unsafe { crate::block::rlibzfs_free(progress.cast()) };
}

#[test]
fn a_summary_has_an_error_of_its_own_for_each_filesystem_that_was_not_mounted() {
    let not_mounted = |resource: &str, errno| Error::NotMounted {
        resource: resource.to_owned(),
        source: Box::new(Error::NoSuchPool(format!("{errno:?}"))),
    };
    let summary = ReceiveSummary {
        received: vec!["tank/b@1".to_owned(), "tank/b@2".to_owned()],
        property_errors: vec![PropertyNotReceived {
            resource: "tank/b".to_owned(),
            property: "quota".to_owned(),
            errno: Errno::EDQUOT,
        }],
        not_mounted: vec![not_mounted("tank/b", Errno::EBUSY), not_mounted("tank/c", Errno::EPERM)],
        bytes_read: 312,
        ..ReceiveSummary::default()
    };
    let mut arena = Arena::default();
    let c = summary.give(&mut arena);
    assert_eq!(texts(c.received, c.num_received), ["tank/b@1", "tank/b@2"]);
    assert_eq!((c.num_skipped, c.num_not_cleared, c.bytes_read), (0, 0, 312));
    let [property] = slice(c.property_errors, c.num_property_errors) else {
        panic!("{}", c.num_property_errors);
    };
    assert_eq!(
        (text(property.property), property.errnum),
        (Some("quota"), Errno::EDQUOT.0)
    );
    let errors = slice(c.not_mounted, c.num_not_mounted);
    let subjects: Vec<_> = errors.iter().map(|error| text(error.subject)).collect();
    assert_eq!(subjects, [Some("tank/b"), Some("tank/c")]);
    assert!(
        errors
            .iter()
            .all(|e| e.code == rlibzfs_code::RLIBZFS_E_MOUNT_NOT_MOUNTED && e.change_applied)
    );
}
