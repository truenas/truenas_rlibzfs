// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::ffi::CStr;
use std::ptr;

use truenas_rlibzfs::NewValue;

use super::*;
use crate::testing::{refusal, same, zeroed};

const fn device(path: &'static CStr, is_file: bool) -> rlibzfs_new_device {
    rlibzfs_new_device {
        path: path.as_ptr(),
        is_file: MaybeUninit::new(is_file),
    }
}

const BOTH: [rlibzfs_new_device; 2] = [device(c"/dev/sda", false), device(c"/b", true)];

fn both<'a>() -> Vec<Device<'a>> {
    vec![Device::Disk("/dev/sda"), Device::File("/b")]
}

fn spec(layout: rlibzfs_vdev_layout) -> rlibzfs_vdev_spec {
    rlibzfs_vdev_spec {
        layout: MaybeUninit::new(layout),
        devices: BOTH.as_ptr(),
        num_devices: BOTH.len(),
        ..zeroed()
    }
}

#[test]
fn a_layout_makes_the_vdev_that_it_names() {
    use rlibzfs_vdev_layout::*;
    let devices = both();
    let raidz = |parity| VdevSpec::RaidZ {
        parity,
        devices: both(),
    };
    let draid = |parity| VdevSpec::DRaid {
        parity,
        data: None,
        spares: 0,
        devices: both(),
    };
    for (layout, expected) in [
        (RLIBZFS_VDEV_LAYOUT_MIRROR, VdevSpec::Mirror(devices)),
        (RLIBZFS_VDEV_LAYOUT_RAIDZ1, raidz(Parity::Single)),
        (RLIBZFS_VDEV_LAYOUT_RAIDZ2, raidz(Parity::Double)),
        (RLIBZFS_VDEV_LAYOUT_RAIDZ3, raidz(Parity::Triple)),
        (RLIBZFS_VDEV_LAYOUT_DRAID1, draid(Parity::Single)),
        (RLIBZFS_VDEV_LAYOUT_DRAID2, draid(Parity::Double)),
        (RLIBZFS_VDEV_LAYOUT_DRAID3, draid(Parity::Triple)),
    ] {
        assert_eq!(unsafe { spec(layout).take() }.unwrap(), expected);
    }
    let one = rlibzfs_vdev_spec {
        devices: &BOTH[1],
        num_devices: 1,
        ..zeroed()
    };
    assert_eq!(unsafe { one.take() }.unwrap(), VdevSpec::Device(Device::File("/b")));
    let sized = rlibzfs_vdev_spec {
        draid_data: 4,
        draid_spares: 1,
        ..spec(RLIBZFS_VDEV_LAYOUT_DRAID2)
    };
    let expected = VdevSpec::DRaid {
        parity: Parity::Double,
        data: Some(4),
        spares: 1,
        devices: both(),
    };
    assert_eq!(unsafe { sized.take() }.unwrap(), expected);
}

#[test]
fn devices_without_a_layout_and_draid_numbers_for_another_layout_are_refused() {
    use rlibzfs_vdev_layout::*;
    let refused = |spec: rlibzfs_vdev_spec| refusal::<VdevSpec<'_>>(unsafe { spec.take() });
    assert_eq!(
        refused(spec(RLIBZFS_VDEV_LAYOUT_DEVICE)),
        "num_devices is 2, and a layout has to be given for any number but 1"
    );
    let data = rlibzfs_vdev_spec {
        draid_data: 1,
        ..spec(RLIBZFS_VDEV_LAYOUT_RAIDZ3)
    };
    assert_eq!(refused(data), "draid_data is given for a vdev that is no dRAID");
    let spares = rlibzfs_vdev_spec {
        draid_spares: 1,
        ..spec(RLIBZFS_VDEV_LAYOUT_MIRROR)
    };
    assert_eq!(refused(spares), "draid_spares is given for a vdev that is no dRAID");
}

#[test]
fn an_optional_device_is_one_that_c_gives_any_part_of() {
    let taken = |device: rlibzfs_new_device| -> Result<Option<Device<'_>>, Fail> { unsafe { device.take() } };
    assert_eq!(taken(zeroed()).unwrap(), None);
    assert_eq!(taken(BOTH[0]).unwrap(), Some(Device::Disk("/dev/sda")));
    assert_eq!(taken(BOTH[1]).unwrap(), Some(Device::File("/b")));
    let pathless = rlibzfs_new_device {
        path: ptr::null(),
        ..BOTH[1]
    };
    assert_eq!(refusal(taken(pathless)), "path is not given");
}

#[test]
fn a_new_pool_has_the_vdevs_properties_features_and_options_that_c_gives() {
    let paths = [c"/s1", c"/s2", c"/l", c"/m", c"/d", c"/c", c"/h"];
    let devices = paths.map(|path| device(path, true));
    let alone = devices.each_ref().map(|device| rlibzfs_vdev_spec {
        devices: device,
        num_devices: 1,
        ..zeroed()
    });
    let vdevs = rlibzfs_pool_vdevs {
        storage: alone.as_ptr(),
        num_storage: 2,
        log: &alone[2],
        num_log: 1,
        special: &alone[3],
        num_special: 1,
        dedup: &alone[4],
        num_dedup: 1,
        cache: &devices[5],
        num_cache: 1,
        spares: &devices[6],
        num_spares: 1,
    };
    let props = |name: &'static CStr, number| rlibzfs_new_prop {
        name: name.as_ptr(),
        text: ptr::null(),
        number,
    };
    let (ashift, recordsize) = (props(c"ashift", 12), props(c"recordsize", 65536));
    let (on, off) = ([c"zstd_compress".as_ptr()], [c"draid".as_ptr()]);
    let c = rlibzfs_create_pool_args {
        name: c"tank".as_ptr(),
        vdevs,
        props: &ashift,
        num_props: 1,
        features: on.as_ptr(),
        num_features: 1,
        disabled_features: off.as_ptr(),
        num_disabled_features: 1,
        root_props: &recordsize,
        num_root_props: 1,
        ..zeroed()
    };
    let file = |path| VdevSpec::Device(Device::File(path));
    let vdevs = PoolVdevs {
        storage: vec![file("/s1"), file("/s2")],
        log: vec![file("/l")],
        special: vec![file("/m")],
        dedup: vec![file("/d")],
        cache: vec![Device::File("/c")],
        spares: vec![Device::File("/h")],
    };
    let mut rust = CreatePoolArgs::new("tank", vdevs);
    rust.set("ashift", 12).unwrap();
    rust.feature("zstd_compress", true).unwrap();
    rust.feature("draid", false).unwrap();
    rust.set_root_dataset("recordsize", NewValue::Number(65536)).unwrap();
    for at in 0..3 {
        let flag = |i| MaybeUninit::new(i == at);
        let c = rlibzfs_create_pool_args {
            force: flag(0),
            dry_run: flag(1),
            mount: flag(2),
            ..c
        };
        (rust.force, rust.dry_run, rust.mount) = (at == 0, at == 1, at == 2);
        same(unsafe { creation(c, None) }.unwrap(), &rust);
    }
    let nameless = rlibzfs_new_device {
        path: ptr::null(),
        ..devices[0]
    };
    let nameless = rlibzfs_vdev_spec {
        devices: &nameless,
        ..alone[0]
    };
    let c = rlibzfs_create_pool_args {
        vdevs: rlibzfs_pool_vdevs {
            log: &nameless,
            ..c.vdevs
        },
        ..c
    };
    assert_eq!(
        refusal(unsafe { creation(c, None) }),
        "vdevs.log[0].devices[0].path is not given"
    );
}
