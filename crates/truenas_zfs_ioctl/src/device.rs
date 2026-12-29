// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::path::Path;

use crate::error::Error;
use crate::kernel::abi::{ModuleVersion, check_kernel, module_version};
use crate::kernel::call::Kernel;
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;
use crate::kernel::sys::{Device, kernel_release};
use crate::kernel::sysfs::{MODULE_DIR, ModuleDir};

/// A handle on the ZFS kernel module that holds `/dev/zfs` and the module's sysfs directory open.
///
/// None of its methods keeps state in the open device, so threads can share a handle.
#[derive(Debug)]
pub struct ZfsDevice {
    pub(crate) kernel: Kernel,
    pub(crate) module: ModuleDir,
    version: ModuleVersion,
}

const _: fn() = || {
    fn shared<T: Send + Sync>() {}
    shared::<ZfsDevice>();
};

impl ZfsDevice {
    /// Opens `/dev/zfs` once the kernel is known to be Linux 6.18 or later and the loaded module a ZFS 2.4 release,
    /// whose structures this crate copies.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedKernel`] when the kernel is older, [`Error::NoModule`] when the module is not loaded,
    /// [`Error::UnsupportedModule`] when it is another release, and [`Error::Open`] when `/dev/zfs` cannot be opened.
    pub fn open() -> Result<Self, Error> {
        Self::open_on(&kernel_release(), Path::new(MODULE_DIR), true)
    }

    pub(crate) fn open_on(release: &str, module: &Path, check_module: bool) -> Result<Self, Error> {
        check_kernel(release)?;
        let module = ModuleDir::open(module)?;
        let version = module_version(&module, check_module)?;
        Ok(Self::new(Kernel::Device(Device::open()?), module, version))
    }

    pub(crate) fn new(kernel: Kernel, module: ModuleDir, version: ModuleVersion) -> Self {
        Self {
            kernel,
            module,
            version,
        }
    }

    pub(crate) fn legacy(&self, ioc: Ioc, input: &ZfsCmd, src: &[u8]) -> Result<Box<ZfsCmd>, Error> {
        self.kernel.legacy(ioc, input, src, &mut Vec::new())
    }

    /// The release of the loaded module.
    pub fn version(&self) -> &ModuleVersion {
        &self.version
    }

    #[cfg(any(test, feature = "__testing"))]
    pub(crate) fn fake(kernel: Kernel) -> Self {
        let module = ModuleDir::open(&std::env::temp_dir()).unwrap();
        let version = ModuleVersion {
            major: 2,
            minor: 4,
            patch: 0,
            release: "test".to_owned(),
        };
        Self::new(kernel, module, version)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kernel_older_than_linux_6_18_is_refused_before_anything_is_opened_with_or_without_the_module_check() {
        let dir = truenas_ros::tempdir().unwrap();
        let absent = dir.path().join("zfs");
        for check_module in [true, false] {
            assert!(
                matches!(
                    ZfsDevice::open_on("6.12.41-production+truenas", &absent, check_module),
                    Err(Error::UnsupportedKernel(release)) if release == "6.12.41-production+truenas"
                ),
                "{check_module}"
            );
        }
    }
}
