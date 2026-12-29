// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_rlibzfs::Errno;

use super::*;
use crate::testing::{errno, last, numbers, text};

#[test]
fn each_state_of_a_vdev_has_the_number_of_the_kernel() {
    numbers(VdevState::code);
    numbers(VdevAux::code);
    numbers(ActionState::code);
    numbers(RebuildState::code);
}

#[test]
fn a_state_that_only_the_kernel_knows_comes_through_as_its_number() {
    let given = |state: VdevState| unsafe { crate::take::number(state.give(&mut Arena::default())) };
    assert_eq!(given(VdevState::Faulted), 5);
    assert_eq!(given(VdevState::Other(99)), 99);
    assert_eq!(given(VdevState::Other(7 + (1 << 32))), u32::MAX);
}

#[test]
fn a_device_without_a_label_is_no_error_and_a_descriptor_that_is_none_is() {
    use std::os::fd::AsRawFd;
    let null = std::fs::File::open("/dev/null").unwrap();
    assert!(unsafe { rlibzfs_read_vdev_label(null.as_raw_fd()) }.is_null());
    assert_eq!(errno(), 0);
    assert!(unsafe { rlibzfs_read_vdev_label(-1) }.is_null());
    assert_eq!(errno(), Errno::EINVAL.0);
    assert_eq!(text(last().text), Some("argument device is -1, which is no descriptor"));
}
