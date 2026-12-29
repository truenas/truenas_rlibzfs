// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;

use crate::error::Error;
use crate::kernel::sysfs::ModuleDir;

/// The version of the loaded ZFS module, as `MODULE_VERSION` gives it in `module/os/linux/zfs/zfs_ioctl_os.c`:
/// `ZFS_META_VERSION`, a `-`, then `ZFS_META_RELEASE`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModuleVersion {
    /// The major version.
    pub major: u32,
    /// The minor version.
    pub minor: u32,
    /// The patch level.
    pub patch: u32,
    /// What follows the `-`, such as `1` or `rc2`.
    pub release: String,
}

impl ModuleVersion {
    fn parse(line: &str) -> Option<Self> {
        let (version, release) = line.split_once('-')?;
        let mut numbers = version.split('.').map(|n| {
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            n.parse().ok()
        });
        let (major, minor, patch) = (numbers.next()??, numbers.next()??, numbers.next()??);
        if numbers.next().is_some() || release.is_empty() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            release: release.to_owned(),
        })
    }

    /// Whether the structures this crate passes to the kernel were checked against this release, which is true of
    /// every ZFS 2.4 release.
    pub fn is_checked(&self) -> bool {
        self.major == 2 && self.minor == 4
    }
}

impl fmt::Display for ModuleVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}-{}", self.major, self.minor, self.patch, self.release)
    }
}

pub(crate) fn module_version(module: &ModuleDir, check: bool) -> Result<ModuleVersion, Error> {
    let line = module.read_line("version")?;
    let version = ModuleVersion::parse(&line).ok_or(Error::BadVersion(line))?;
    if check && !version.is_checked() {
        return Err(Error::UnsupportedModule(version));
    }
    Ok(version)
}

pub(crate) fn check_kernel(release: &str) -> Result<(), Error> {
    let mut numbers = release.split(['.', '-', '+']).map(|n| n.parse::<u32>().ok());
    match (numbers.next().flatten(), numbers.next().flatten()) {
        (Some(major), Some(minor)) if (major, minor) >= (6, 18) => Ok(()),
        _ => Err(Error::UnsupportedKernel(release.to_owned())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version_file(text: &str) -> (truenas_ros::TempDir, ModuleDir) {
        let dir = truenas_ros::tempdir().unwrap();
        std::fs::write(dir.path().join("version"), text).unwrap();
        let module = ModuleDir::open(dir.path()).unwrap();
        (dir, module)
    }

    #[test]
    fn versions_parse_as_the_module_writes_them() {
        let parsed = ModuleVersion::parse("2.4.99-12_gabc1234").unwrap();
        assert_eq!((parsed.major, parsed.minor, parsed.patch), (2, 4, 99));
        assert_eq!(parsed.release, "12_gabc1234");
        assert_eq!(ModuleVersion::parse("2.4.0-rc1").unwrap().to_string(), "2.4.0-rc1");
        for bad in [
            "2.4.4",
            "2.4-1",
            "2.4.4.1-1",
            "2.4.+4-1",
            "2..4-1",
            "2.4.4-",
            "v2.4.4-1",
            " 2.4.4-1",
        ] {
            assert_eq!(ModuleVersion::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_zfs_2_4_passes_the_check() {
        let (_dir, module) = version_file("2.4.5-1\n");
        assert_eq!(module_version(&module, true).unwrap().to_string(), "2.4.5-1");
        for other in ["2.3.4-1\n", "2.5.0-1\n", "3.4.0-1\n"] {
            let (_dir, module) = version_file(other);
            assert!(
                matches!(module_version(&module, true), Err(Error::UnsupportedModule(_))),
                "{other:?}"
            );
            assert_eq!(module_version(&module, false).unwrap().to_string(), other.trim_end());
        }
        for bad in ["2.4.5-1", "2.4.5-1\n2.4.6-1\n"] {
            let (_dir, module) = version_file(bad);
            assert!(
                matches!(module_version(&module, false), Err(Error::Sysfs { .. })),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn only_linux_6_18_and_later_passes_the_kernel_check() {
        for supported in [
            "6.18.70-production+truenas",
            "6.18",
            "6.18-rc1",
            "6.19.1",
            "7.0.0",
            "10.0",
        ] {
            assert!(check_kernel(supported).is_ok(), "{supported:?}");
        }
        for other in [
            "6.12.41-production+truenas",
            "6.17.13",
            "6.9.1",
            "5.19.0",
            "6",
            "",
            "Linux 6.18",
            "6.x.18",
        ] {
            assert!(
                matches!(check_kernel(other), Err(Error::UnsupportedKernel(release)) if release == other),
                "{other:?}"
            );
        }
    }
}
