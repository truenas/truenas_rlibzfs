// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use truenas_nvpair::{NvList, NvValue};

use crate::device::ZfsDevice;
use crate::error::{Errno, Error, N_MORE_ERRORS};
use crate::kernel::call::{pack, returned_list};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;
use crate::kernel::sys::zeroed;

const MEMORY_LIMIT_PARAMETER: &str = "parameters/zfs_lua_max_memlimit";

/// The instruction limit a program gets by default, and the most it may have ten times that
/// (`ZCP_DEFAULT_INSTRLIMIT`, `include/sys/fs/zfs.h`).
pub const DEFAULT_INSTRUCTION_LIMIT: u64 = 10_000_000;
/// The memory limit a program gets by default, and the most it may have ten times that (`ZCP_DEFAULT_MEMLIMIT`).
pub const DEFAULT_MEMORY_LIMIT: u64 = 10 * 1024 * 1024;

/// What [`ZfsDevice::channel_program`] runs.
#[derive(Clone, Copy, Debug)]
pub struct ChannelProgramArgs<'a> {
    /// The pool it runs in.
    pub pool: &'a str,
    /// The Lua source.
    pub program: &'a str,
    /// The argument the program gets as `...`.
    pub arg: &'a NvList,
    /// Whether it runs in syncing context, where it can change the pool, rather than read it only.
    pub sync: bool,
    /// The most Lua instructions it may run.
    pub instruction_limit: u64,
    /// The most memory it may have, in bytes, which is also the size of the buffer its result comes back in. The
    /// kernel takes at most `zfs_lua_max_memlimit`, a module parameter that is ten times
    /// [`DEFAULT_MEMORY_LIMIT`] unless it was changed.
    pub memory_limit: u64,
}

impl ZfsDevice {
    /// Runs a channel program (`ZFS_IOC_CHANNEL_PROGRAM`; `zcp_eval`, `module/zfs/zcp.c`). A program in syncing
    /// context runs in one transaction group, alone, and what it changes is done all at once when it returns. It
    /// needs the privilege of the pool's configuration whatever it does (`zfs_secpolicy_config`,
    /// `module/zfs/zfs_ioctl.c`).
    ///
    /// Returns the kernel's output list, whose `return` holds what the program returned. The output comes back in
    /// a buffer of [`ChannelProgramArgs::memory_limit`] bytes, which is not grown, as `lzc_channel_program` sizes it
    /// (`lib/libzfs_core/libzfs_core.c`). The buffer is made of fresh zeroed pages, so that only what the kernel
    /// writes into it costs memory. A memory limit that the kernel would refuse is refused before the buffer is
    /// made, against `zfs_lua_max_memlimit` as the module's sysfs directory shows it. When that cannot be read, the
    /// kernel is left to refuse it.
    ///
    /// # Errors
    ///
    /// [`Error::ProgramFailed`] for a program that did not run to its end, with the kernel's output list.
    /// [`Error::Failed`] with `EINVAL` for a limit of zero or past the most, `ENOMEM` for a buffer that cannot be made
    /// or a result larger than it, and `EPERM` without the privilege. The kernel cuts a result that does not fit down
    /// to a count of what it left out and reports success (`nvlist_smush`, `module/zfs/zfs_ioctl.c`), so a program in
    /// syncing context that gets `ENOMEM` has made its changes.
    pub fn channel_program(&self, args: &ChannelProgramArgs<'_>) -> Result<NvList, Error> {
        let ioc = Ioc::ChannelProgram;
        let mut list = NvList::new();
        list.push_string("program", args.program)
            .map_err(|_| Error::BadName("a program with a NUL".to_owned()))?;
        list.push("arg", NvValue::Nvlist(args.arg.clone()))
            .expect("a short name");
        list.push("sync", NvValue::BooleanValue(args.sync))
            .expect("a short name");
        list.push("instrlimit", args.instruction_limit).expect("a short name");
        list.push("memlimit", args.memory_limit).expect("a short name");
        let most = self
            .module
            .read_line(MEMORY_LIMIT_PARAMETER)
            .ok()
            .and_then(|text| text.parse::<u64>().ok());
        if args.memory_limit == 0 || most.is_some_and(|most| args.memory_limit > most) {
            return Err(Error::from_errno(ioc, Errno::EINVAL));
        }
        let mut dst = usize::try_from(args.memory_limit)
            .ok()
            .and_then(zeroed)
            .ok_or_else(|| Error::from_errno(ioc, Errno::ENOMEM))?;
        let input = ZfsCmd::named(args.pool)?;
        let (out, result) = self.kernel.call_once(ioc, &input, &pack(ioc, &list)?, &mut dst);
        match (result, returned_list(ioc, &out, &dst)?) {
            (Ok(()), Some(output)) if output.contains(N_MORE_ERRORS) => Err(Error::from_errno(ioc, Errno::ENOMEM)),
            (Ok(()), Some(output)) => Ok(output),
            (Ok(()), None) => Err(Error::BadReply {
                ioc,
                what: "no output list",
            }),
            (Err(errno), Some(output)) if !output.is_empty() => Err(Error::ProgramFailed { errno, output }),
            (Err(errno), _) => Err(Error::from_errno(ioc, errno)),
        }
    }
}

#[cfg(test)]
mod tests;
