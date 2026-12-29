// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::error::Errno;
use crate::kernel::sysfs::ModuleDir;
use crate::testing::{fake, name, put_nvlist, smush};

fn args<'a>(arg: &'a NvList, memory_limit: u64) -> ChannelProgramArgs<'a> {
    ChannelProgramArgs {
        pool: "tank",
        program: "return 1",
        arg,
        sync: false,
        instruction_limit: DEFAULT_INSTRUCTION_LIMIT,
        memory_limit,
    }
}

#[test]
fn a_program_gets_a_buffer_of_its_memory_limit_that_is_not_grown() {
    let calls = Arc::new(AtomicUsize::new(0));
    let sent = Arc::new(Mutex::new(None));
    let (count, seen) = (Arc::clone(&calls), Arc::clone(&sent));
    let dev = fake(move |ioc, cmd, src, dst| {
        count.fetch_add(1, Ordering::Relaxed);
        *seen.lock().unwrap() = Some((ioc, name(cmd), NvList::unpack(src).unwrap(), dst.len()));
        let mut out = NvList::new();
        out.push("return", vec![0u8; 8192]).unwrap();
        put_nvlist(cmd, dst, &smush(&out, dst.len())?)
    });
    let mut arg = NvList::new();
    arg.push("snaps", NvValue::Nvlist(NvList::new())).unwrap();
    let err = dev.channel_program(&args(&arg, 4096)).unwrap_err();
    assert_eq!(err.errno(), Some(Errno::ENOMEM));
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let (ioc, pool, list, size) = sent.lock().unwrap().take().unwrap();
    assert_eq!((ioc, pool.as_str(), size), (Ioc::ChannelProgram, "tank", 4096));
    assert_eq!(list.lookup::<&str>("program").unwrap(), "return 1");
    assert_eq!(list.get("arg"), Some(&NvValue::Nvlist(arg.clone())));
    assert_eq!(list.get("sync"), Some(&NvValue::BooleanValue(false)));
    assert_eq!(list.lookup::<u64>("instrlimit").unwrap(), DEFAULT_INSTRUCTION_LIMIT);
    assert_eq!(list.lookup::<u64>("memlimit").unwrap(), 4096);
    let out = dev.channel_program(&args(&arg, DEFAULT_MEMORY_LIMIT)).unwrap();
    assert_eq!(out.get("return"), Some(&NvValue::Uint8Array(vec![0; 8192])));
}

#[test]
fn a_failed_program_carries_the_kernels_output_with_its_error() {
    let dev = fake(|_, cmd, _, dst| {
        let mut out = NvList::new();
        out.push_string("error", "[string \"channel program\"]:1: boom")
            .unwrap();
        put_nvlist(cmd, dst, &out)?;
        Err(Errno::ECHRNG)
    });
    let err = dev
        .channel_program(&args(&NvList::new(), DEFAULT_MEMORY_LIMIT))
        .unwrap_err();
    let Error::ProgramFailed {
        errno: Errno::ECHRNG,
        output,
    } = &err
    else {
        panic!("{err:?}");
    };
    assert_eq!(
        output.lookup::<&str>("error").unwrap(),
        "[string \"channel program\"]:1: boom"
    );
    assert!(
        err.to_string().ends_with(": [string \"channel program\"]:1: boom"),
        "{err}"
    );
}

#[test]
fn a_memory_limit_the_kernel_would_refuse_is_refused_before_a_buffer_is_made_for_it() {
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    let mut dev = fake(move |_, cmd, _, dst| {
        count.fetch_add(1, Ordering::Relaxed);
        let mut out = NvList::new();
        out.push("return", 1u64).unwrap();
        put_nvlist(cmd, dst, &out)
    });
    let refused = |dev: &ZfsDevice, limit| dev.channel_program(&args(&NvList::new(), limit)).unwrap_err().errno();
    assert_eq!(refused(&dev, 0), Some(Errno::EINVAL));
    assert_eq!(refused(&dev, u64::MAX), Some(Errno::ENOMEM));
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let module = truenas_ros::tempdir().unwrap();
    std::fs::create_dir(module.path().join("parameters")).unwrap();
    std::fs::write(module.path().join("parameters/zfs_lua_max_memlimit"), "1048576\n").unwrap();
    dev.module = ModuleDir::open(module.path()).unwrap();
    for limit in [0, 1_048_577, u64::MAX] {
        assert_eq!(refused(&dev, limit), Some(Errno::EINVAL), "{limit}");
    }
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    dev.channel_program(&args(&NvList::new(), 1_048_576)).unwrap();
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}
