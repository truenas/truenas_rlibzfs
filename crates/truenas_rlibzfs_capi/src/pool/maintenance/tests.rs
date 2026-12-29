// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use super::*;
use crate::testing::{refusal, same, zeroed};

#[test]
fn a_change_of_a_pool_has_the_properties_and_features_that_c_gives() {
    let comment = rlibzfs_new_prop {
        name: c"comment".as_ptr(),
        text: c"x".as_ptr(),
        number: 0,
    };
    let feature = c"lz4_compress".as_ptr();
    let c = rlibzfs_set_pool_properties_args {
        pool: c"tank".as_ptr(),
        props: &comment,
        num_props: 1,
        features: &feature,
        num_features: 1,
    };
    let mut rust = SetPoolPropertiesArgs::new("tank");
    rust.set("comment", "x")
        .unwrap()
        .enable_feature("lz4_compress")
        .unwrap();
    same(unsafe { setting(&raw const c) }.unwrap(), rust);
}

#[test]
fn only_the_start_of_a_trim_takes_a_rate_or_secure() {
    use rlibzfs_pool_trim::*;
    let trimmed = |trim: MaybeUninit<rlibzfs_pool_trim>, rate, secure| {
        let c = rlibzfs_trim_pool_args {
            pool: c"tank".as_ptr(),
            trim,
            rate,
            secure: MaybeUninit::new(secure),
            ..zeroed()
        };
        unsafe { trimming(&raw const c, |args| Ok(args.trim)) }
    };
    let start = |rate, secure| trimmed(MaybeUninit::new(RLIBZFS_POOL_TRIM_START), rate, secure).unwrap();
    assert_eq!(start(5, false), PoolTrim::Start { rate: 5, secure: false });
    assert_eq!(start(0, true), PoolTrim::Start { rate: 0, secure: true });
    for (trim, expected) in [
        (RLIBZFS_POOL_TRIM_SUSPEND, PoolTrim::Suspend),
        (RLIBZFS_POOL_TRIM_CANCEL, PoolTrim::Cancel),
    ] {
        let trim = MaybeUninit::new(trim);
        assert_eq!(trimmed(trim, 0, false).unwrap(), expected);
        assert_eq!(
            refusal(trimmed(trim, 5, false)),
            "rate is given, but not to start a trim"
        );
        assert_eq!(
            refusal(trimmed(trim, 0, true)),
            "secure is given, but not to start a trim"
        );
    }
    assert_eq!(refusal(trimmed(zeroed(), 0, false)), "trim is 0, which it cannot be");
}

#[test]
fn only_initializing_and_trimming_are_waited_for_on_one_vdev() {
    use rlibzfs_wait_activity::*;
    let awaited = |activity, vdev_guid| {
        let c = rlibzfs_wait_for_activity_args {
            pool: c"tank".as_ptr(),
            activity: MaybeUninit::new(activity),
            vdev_guid,
        };
        unsafe { waiting(&raw const c) }.map(|args| args.activity)
    };
    for (activity, expected) in [
        (
            RLIBZFS_WAIT_ACTIVITY_CHECKPOINT_DISCARD,
            WaitActivity::CheckpointDiscard,
        ),
        (RLIBZFS_WAIT_ACTIVITY_FREE, WaitActivity::Free),
        (RLIBZFS_WAIT_ACTIVITY_REPLACE, WaitActivity::Replace),
        (RLIBZFS_WAIT_ACTIVITY_REMOVE, WaitActivity::Remove),
        (RLIBZFS_WAIT_ACTIVITY_RESILVER, WaitActivity::Resilver),
        (RLIBZFS_WAIT_ACTIVITY_SCRUB, WaitActivity::Scrub),
        (RLIBZFS_WAIT_ACTIVITY_RAIDZ_EXPAND, WaitActivity::RaidzExpand),
    ] {
        assert_eq!(awaited(activity, 0).unwrap(), expected);
        let refused = refusal(awaited(activity, 7));
        assert_eq!(refused, "vdev_guid is given for an activity of the whole pool");
    }
    for (guid, expected) in [(0, None), (7, Some(7))] {
        let initialize = awaited(RLIBZFS_WAIT_ACTIVITY_INITIALIZE, guid).unwrap();
        assert_eq!(initialize, WaitActivity::Initialize(expected));
        let trim = awaited(RLIBZFS_WAIT_ACTIVITY_TRIM, guid).unwrap();
        assert_eq!(trim, WaitActivity::Trim(expected));
    }
}

#[test]
fn a_prune_is_by_percentage_or_by_age_but_not_by_both() {
    let pruned = |percentage, older_than_days| {
        let c = rlibzfs_prune_dedup_table_args {
            pool: c"tank".as_ptr(),
            percentage,
            older_than_days,
        };
        unsafe { pruning(&raw const c) }.map(|args| args.prune)
    };
    assert_eq!(pruned(5, 0).unwrap(), DedupPrune::Percentage(5));
    assert_eq!(pruned(0, 5).unwrap(), DedupPrune::OlderThanDays(5));
    assert_eq!(pruned(256 + 5, 0).unwrap(), DedupPrune::Percentage(255));
    assert_eq!(
        refusal(pruned(0, 0)),
        "percentage is not given, and older_than_days is not either"
    );
    assert_eq!(refusal(pruned(5, 5)), "older_than_days is given as well as percentage");
}
