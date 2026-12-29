// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use truenas_ros::AT_FDCWD;
use truenas_ros::sync_fs::dir::read_names;
use truenas_ros::sync_fs::{OFlag, OpenHow, ResolveFlag, openat2};

use crate::error::Error;

pub(crate) const MODULE_DIR: &str = "/sys/module/zfs";

#[derive(Debug)]
pub(crate) struct ModuleDir {
    fd: OwnedFd,
    path: PathBuf,
}

impl ModuleDir {
    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        let how = OpenHow::new()
            .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS);
        match openat2(AT_FDCWD, path, how) {
            Ok(fd) => Ok(Self {
                fd,
                path: path.to_owned(),
            }),
            Err(errno) => Err(Error::NoModule {
                path: path.to_owned(),
                source: errno.into(),
            }),
        }
    }

    fn open_beneath(&self, name: &str, flags: OFlag) -> Result<OwnedFd, Error> {
        let how = OpenHow::new()
            .flags(flags | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_NO_XDEV);
        openat2(&self.fd, name, how).map_err(|errno| self.error(name, errno.into()))
    }

    pub(crate) fn read(&self, name: &str) -> Result<String, Error> {
        let mut text = String::new();
        File::from(self.open_beneath(name, OFlag::O_RDONLY)?)
            .read_to_string(&mut text)
            .map_err(|e| self.error(name, e))?;
        Ok(text)
    }

    pub(crate) fn read_line(&self, name: &str) -> Result<String, Error> {
        let mut text = self.read(name)?;
        if text.pop() != Some('\n') || text.contains('\n') {
            return Err(self.invalid(name, "a value that is not one line"));
        }
        Ok(text)
    }

    pub(crate) fn read_flag(&self, name: &str) -> Result<bool, Error> {
        match self.read_line(name)?.as_str() {
            "0" => Ok(false),
            "1" => Ok(true),
            _ => Err(self.invalid(name, "a flag that is neither 0 nor 1")),
        }
    }

    pub(crate) fn names(&self, name: &str) -> Result<Vec<String>, Error> {
        let fd = self.open_beneath(name, OFlag::O_RDONLY | OFlag::O_DIRECTORY)?;
        let entries = read_names(&fd).map_err(|errno| self.error(name, errno.into()))?;
        let mut names = entries
            .into_iter()
            .map(|entry| String::from_utf8(entry.name).map_err(|_| self.invalid(name, "a name that is not UTF-8")))
            .collect::<Result<Vec<_>, _>>()?;
        names.sort_unstable();
        Ok(names)
    }

    fn error(&self, name: &str, source: io::Error) -> Error {
        Error::Sysfs {
            path: self.path.join(name),
            source,
        }
    }

    pub(crate) fn invalid(&self, name: &str, what: &'static str) -> Error {
        self.error(name, io::Error::new(io::ErrorKind::InvalidData, what))
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    #[test]
    fn a_symlink_beneath_the_module_directory_is_not_followed() {
        let dir = truenas_ros::tempdir().unwrap();
        std::fs::write(dir.path().join("target"), "2.4.4-1\n").unwrap();
        symlink("target", dir.path().join("version")).unwrap();
        let module = ModuleDir::open(dir.path()).unwrap();
        assert_eq!(module.read_line("target").unwrap(), "2.4.4-1");
        let Err(Error::Sysfs { source, .. }) = module.read("version") else {
            panic!("the symlink was followed");
        };
        assert_eq!(source.raw_os_error(), Some(truenas_ros::libc::ELOOP));
        let Err(Error::Sysfs { source, .. }) = module.read("../escape") else {
            panic!("a path above the module directory was opened");
        };
        assert_eq!(source.raw_os_error(), Some(truenas_ros::libc::EXDEV));
    }
}
