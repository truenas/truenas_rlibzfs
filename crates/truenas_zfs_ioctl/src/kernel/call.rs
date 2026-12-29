// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::fmt;

use truenas_nvpair::NvList;

use crate::error::{Errno, Error};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;
use crate::kernel::sys::Device;

pub(crate) const LEGACY_DST_SIZE: usize = 256 * 1024;
pub(crate) const NEW_DST_SIZE: usize = 128 * 1024;

#[cfg(any(test, feature = "__testing"))]
pub(crate) type Fake = Box<dyn Fn(Ioc, &mut ZfsCmd, &[u8], &mut [u8]) -> Result<(), Errno> + Send + Sync>;

pub(crate) enum Kernel {
    Device(Device),
    #[cfg(any(test, feature = "__testing"))]
    Fake(Fake),
}

impl fmt::Debug for Kernel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Device(device) => device.fmt(f),
            #[cfg(any(test, feature = "__testing"))]
            Self::Fake(_) => f.write_str("Fake"),
        }
    }
}

impl Kernel {
    fn ioctl(&self, ioc: Ioc, cmd: &mut ZfsCmd, src: &[u8], dst: &mut [u8]) -> Result<(), Errno> {
        match self {
            Self::Device(device) => device.ioctl(ioc, cmd, src, dst),
            #[cfg(any(test, feature = "__testing"))]
            Self::Fake(fake) => fake(ioc, cmd, src, dst),
        }
    }

    pub(crate) fn reopen(&self) -> Result<Device, Error> {
        match self {
            Self::Device(_) => Device::open(),
            #[cfg(any(test, feature = "__testing"))]
            Self::Fake(_) => Ok(Device::fake()),
        }
    }

    /// Sends `input`, growing `dst` to twice the size the kernel asks for while it says that its output list does
    /// not fit, as `lzc_ioctl` does (`lib/libzfs_core/libzfs_core.c`), which never grows the buffer of a channel
    /// program, since its size is the program's memory limit. The kernel copies the structure back even when
    /// it fails, so a list ioctl's copy has already moved its cookie past the entry it could not return, and each
    /// retry sends `input` again.
    pub(crate) fn call(&self, ioc: Ioc, input: &ZfsCmd, src: &[u8], dst: &mut Vec<u8>) -> Result<Box<ZfsCmd>, Errno> {
        let (cmd, result) = self.call_keeping_cmd(ioc, input, src, dst);
        result.map(|()| cmd)
    }

    pub(crate) fn legacy(&self, ioc: Ioc, input: &ZfsCmd, src: &[u8], dst: &mut Vec<u8>) -> Result<Box<ZfsCmd>, Error> {
        self.call(ioc, input, src, dst)
            .map_err(|errno| Error::from_errno(ioc, errno))
    }

    pub(crate) fn call_keeping_cmd(
        &self,
        ioc: Ioc,
        input: &ZfsCmd,
        src: &[u8],
        dst: &mut Vec<u8>,
    ) -> (Box<ZfsCmd>, Result<(), Errno>) {
        let mut cmd = Box::new(input.clone());
        loop {
            match self.ioctl(ioc, &mut cmd, src, dst) {
                Err(Errno::ENOMEM) if cmd.zc_nvlist_dst_size > dst.len() as u64 => {
                    let Some(size) = usize::try_from(cmd.zc_nvlist_dst_size)
                        .ok()
                        .map(|size| size.saturating_mul(2))
                        .filter(|&size| dst.try_reserve_exact(size - dst.len()).is_ok())
                    else {
                        return (cmd, Err(Errno::ENOMEM));
                    };
                    dst.resize(size, 0);
                    cmd.as_mut().clone_from(input);
                }
                result => return (cmd, result),
            }
        }
    }

    pub(crate) fn call_once(
        &self,
        ioc: Ioc,
        input: &ZfsCmd,
        src: &[u8],
        dst: &mut [u8],
    ) -> (Box<ZfsCmd>, Result<(), Errno>) {
        let mut cmd = Box::new(input.clone());
        let result = self.ioctl(ioc, &mut cmd, src, dst);
        (cmd, result)
    }

    /// Sends a new-style ioctl and returns what the ioctl returned with its output list, which the kernel copies out
    /// whether or not the ioctl failed (`zfsdev_ioctl_common`, `module/zfs/zfs_ioctl.c`).
    pub(crate) fn new_style_raw(
        &self,
        ioc: Ioc,
        input: &ZfsCmd,
        src: &[u8],
        dst: &mut Vec<u8>,
    ) -> Result<(Result<(), Errno>, Option<NvList>), Error> {
        let (out, result) = self.call_keeping_cmd(ioc, input, src, dst);
        Ok((result, returned_list(ioc, &out, dst)?))
    }

    pub(crate) fn new_style(&self, ioc: Ioc, name: &str, args: &NvList) -> Result<NvList, Error> {
        self.new_style_packed(ioc, name, &pack(ioc, args)?)
    }

    pub(crate) fn new_style_packed(&self, ioc: Ioc, name: &str, src: &[u8]) -> Result<NvList, Error> {
        let input = ZfsCmd::named(name)?;
        let mut dst = vec![0; NEW_DST_SIZE.max(src.len().saturating_mul(2))];
        match self.new_style_raw(ioc, &input, src, &mut dst)? {
            (Ok(()), Some(list)) => Ok(list),
            (Ok(()), None) => Err(Error::BadReply {
                ioc,
                what: "no output list",
            }),
            (Err(errno), list) => Err(match list.as_ref().and_then(|list| ioc.failed_items(list)) {
                Some(items) => Error::items(ioc, errno, items),
                None => Error::from_errno(ioc, errno),
            }),
        }
    }
}

pub(crate) fn pack(ioc: Ioc, list: &NvList) -> Result<Vec<u8>, Error> {
    list.pack_native().map_err(|source| Error::Encode { ioc, source })
}

pub(crate) fn returned_list(ioc: Ioc, cmd: &ZfsCmd, dst: &[u8]) -> Result<Option<NvList>, Error> {
    if cmd.zc_nvlist_dst_filled != 0 && cmd.zc_nvlist_dst_size <= dst.len() as u64 {
        output(ioc, cmd, dst).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn output(ioc: Ioc, cmd: &ZfsCmd, dst: &[u8]) -> Result<NvList, Error> {
    if cmd.zc_nvlist_dst_filled == 0 {
        return Err(Error::BadReply {
            ioc,
            what: "no output list",
        });
    }
    let len = usize::try_from(cmd.zc_nvlist_dst_size)
        .ok()
        .filter(|&len| len <= dst.len())
        .ok_or(Error::BadReply {
            ioc,
            what: "an output list larger than its buffer",
        })?;
    NvList::unpack(&dst[..len]).map_err(|source| Error::Decode { ioc, source })
}

pub(crate) fn set_name(cmd: &mut ZfsCmd, name: &str) -> Result<(), Error> {
    put_str(&mut cmd.zc_name, name)
}

impl ZfsCmd {
    pub(crate) fn named(name: &str) -> Result<Box<Self>, Error> {
        let mut cmd = Self::new();
        set_name(&mut cmd, name)?;
        Ok(cmd)
    }
}

pub(crate) fn push_name(list: &mut NvList, key: &str, name: &str) -> Result<(), Error> {
    list.push_string(key, name).map_err(|_| Error::BadName(name.to_owned()))
}

pub(crate) fn set_value(cmd: &mut ZfsCmd, value: &str) -> Result<(), Error> {
    put_str(&mut cmd.zc_value, value)
}

fn put_str(field: &mut [u8], text: &str) -> Result<(), Error> {
    if text.len() >= field.len() || text.contains('\0') {
        return Err(Error::BadName(text.to_owned()));
    }
    field[..text.len()].copy_from_slice(text.as_bytes());
    field[text.len()..].fill(0);
    Ok(())
}

pub(crate) fn string(ioc: Ioc, field: &[u8]) -> Result<String, Error> {
    let len = field.iter().position(|&b| b == 0).ok_or(Error::BadReply {
        ioc,
        what: "a name without its NUL",
    })?;
    String::from_utf8(field[..len].to_vec()).map_err(|_| Error::BadReply {
        ioc,
        what: "a name that is not UTF-8",
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::testing::{fake_kernel as fake, put_nvlist};

    fn big_list(len: usize) -> NvList {
        let mut list = NvList::new();
        list.push("blob", vec![7u8; len]).unwrap();
        list
    }

    #[test]
    fn a_retry_sends_the_input_again_and_not_the_copy_the_kernel_returned() {
        let configs = big_list(LEGACY_DST_SIZE);
        let generation = Mutex::new(1u64);
        let kernel = fake(move |_, cmd, _, dst| {
            let current = *generation.lock().unwrap();
            if cmd.zc_cookie == current {
                return Err(Errno::EEXIST);
            }
            cmd.zc_cookie = current;
            put_nvlist(cmd, dst, &configs)
        });
        let mut dst = vec![0; LEGACY_DST_SIZE];
        let out = kernel.call(Ioc::PoolConfigs, &ZfsCmd::new(), &[], &mut dst).unwrap();
        assert_eq!(out.zc_cookie, 1);
        assert!(dst.len() > LEGACY_DST_SIZE);
        assert_eq!(output(Ioc::PoolConfigs, &out, &dst).unwrap(), big_list(LEGACY_DST_SIZE));
    }

    #[test]
    fn an_enomem_that_is_not_about_the_buffer_is_returned_at_once() {
        let calls = AtomicUsize::new(0);
        let kernel = fake(move |_, _, _, _| {
            assert_eq!(calls.fetch_add(1, Ordering::Relaxed), 0, "the ioctl was sent again");
            Err(Errno::ENOMEM)
        });
        let mut dst = vec![0; 16];
        assert_eq!(
            kernel.call(Ioc::PoolStats, &ZfsCmd::new(), &[], &mut dst).err(),
            Some(Errno::ENOMEM)
        );
        assert_eq!(dst.len(), 16);
    }

    #[test]
    fn names_that_the_name_buffer_cannot_hold_are_refused() {
        let mut cmd = ZfsCmd::new();
        let longest = "p".repeat(cmd.zc_name.len() - 1);
        set_name(&mut cmd, &longest).unwrap();
        assert_eq!(string(Ioc::ObjsetStats, &cmd.zc_name).unwrap(), longest);
        for bad in ["p".repeat(cmd.zc_name.len()), "pool\0/fs".to_owned()] {
            assert!(matches!(set_name(&mut cmd, &bad), Err(Error::BadName(_))));
        }
        set_name(&mut cmd, "tank").unwrap();
        assert_eq!(string(Ioc::ObjsetStats, &cmd.zc_name).unwrap(), "tank");
    }
}
