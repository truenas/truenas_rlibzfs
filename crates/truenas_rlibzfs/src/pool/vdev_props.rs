// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::NvList;
use truenas_zfs_ioctl::{Errno, Ioc, VdevGetPropsArgs};

use crate::error::Error;
use crate::props::{VdevProp, VdevProps, is_user_prop, kernel_props};
use crate::zfs::Zfs;

/// What [`Zfs::vdev_properties`] asks for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VdevPropertiesArgs<'a> {
    /// The pool.
    pub pool: &'a str,
    /// The GUID of the vdev.
    pub guid: u64,
}

/// The numbers `vdev_prop_get` reads from the vdev's ZAP (`module/zfs/vdev.c`).
const ZAP_NUMBERS: [VdevProp; 10] = [
    VdevProp::Allocating,
    VdevProp::ChecksumN,
    VdevProp::ChecksumT,
    VdevProp::IoN,
    VdevProp::IoT,
    VdevProp::SlowIoN,
    VdevProp::SlowIoT,
    VdevProp::Autosit,
    VdevProp::SlowIoEvents,
    VdevProp::Scheduler,
];

/// The properties that `zpool_get_vdev_prop_value` leaves out rather than default when the kernel does
/// (`lib/libzfs/libzfs_pool.c`).
const NO_DEFAULT: [VdevProp; 4] = [
    VdevProp::TrimSupport,
    VdevProp::RaidzExpanding,
    VdevProp::SitOut,
    VdevProp::AllocBias,
];

impl Zfs {
    /// The properties of the vdev of a pool with the GUID, as `zpool get all POOL VDEV` shows them
    /// (`ZFS_IOC_VDEV_GET_PROPS`), with the default of each that the kernel leaves out, as `zpool_get_vdev_prop_value`
    /// adds it (`lib/libzfs/libzfs_pool.c`).
    ///
    /// The kernel stops at the first property of a request that it keeps in the vdev's ZAP and finds unset
    /// (`vdev_prop_get`, `module/zfs/vdev.c`), so each of those goes in a request of its own and the rest share one.
    /// It lists the strings the ZAP holds when asked for no property, which is how the user properties are found. A
    /// spare or cache device has no ZAP, which the kernel fails to list with `EINVAL`, and so no user properties.
    ///
    /// # Errors
    ///
    /// Those of [`ZfsDevice::vdev_get_props`](truenas_zfs_ioctl::ZfsDevice::vdev_get_props).
    pub fn vdev_properties(&self, args: &VdevPropertiesArgs<'_>) -> Result<VdevProps, Error> {
        let ioc = Ioc::VdevGetProps;
        let get = |props: Option<&[&str]>| {
            self.device().vdev_get_props(&VdevGetPropsArgs {
                pool: args.pool,
                guid: args.guid,
                props,
            })
        };
        let shared: Vec<&str> = VdevProp::ALL
            .iter()
            .filter(|&&prop| !ZAP_NUMBERS.contains(&prop) && prop != VdevProp::Comment && prop != VdevProp::Bootsize)
            .map(|prop| prop.name())
            .collect();
        let mut lists = vec![get(Some(&shared))?];
        for prop in ZAP_NUMBERS {
            lists.push(get(Some(&[prop.name()]))?);
        }
        let stored = match get(None) {
            Err(e) if e.errno() == Some(Errno::EINVAL) => NvList::new(),
            stored => stored?,
        };
        let strings: Vec<&str> = stored
            .iter()
            .filter_map(|pair| pair.name_str())
            .filter(|&name| name == VdevProp::Comment.name() || is_user_prop(name))
            .collect();
        if !strings.is_empty() {
            lists.push(get(Some(&strings))?);
        }
        kernel_props(ioc, &lists, &NO_DEFAULT)
    }
}
