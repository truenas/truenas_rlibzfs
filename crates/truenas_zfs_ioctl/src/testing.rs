// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT
//! A fake kernel and the command structure, for the tests of this crate and of crates built on it.

use std::path::PathBuf;
use std::process::Command;

use truenas_nvpair::{NvList, NvValue};
use truenas_ros::TempDir;

pub use crate::kernel::cmd::{DmuObjsetStats, ZfsCmd};
pub use crate::kernel::sys::{broken_pipe_blocked, file_of, in_secret_memory, own_memory, pipe_size_of};

use crate::dataset::userspace::{DOMAIN_LEN, USERACCT_LEN, UserAccount};
use crate::device::ZfsDevice;
use crate::error::Errno;
use crate::kernel::call::{self, Kernel};
use crate::kernel::ioc::Ioc;
use crate::kernel::sysfs::ModuleDir;

/// The size of a bookmark in the error log's buffer, in which the kernel counts that buffer's size.
pub const BOOKMARK_SIZE: usize = crate::kernel::sys::BOOKMARK_SIZE;

/// The module's sysfs directory.
pub const MODULE_DIR: &str = crate::kernel::sysfs::MODULE_DIR;

/// The text of a file of the ZFS tree that `ZFS_SRC` names. A test that compares with it skips when it cannot be read,
/// unless `TRUENAS_RLIBZFS_REQUIRE_ZFS_SRC` is set.
pub fn zfs_source(relative: &str) -> Option<String> {
    std::env::var("ZFS_SRC")
        .map_err(|e| format!("ZFS_SRC: {e}"))
        .and_then(|root| {
            let path = PathBuf::from(root).join(relative);
            std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))
        })
        .inspect_err(|why| {
            assert!(
                std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_ZFS_SRC").is_none(),
                "TRUENAS_RLIBZFS_REQUIRE_ZFS_SRC is set but {why}"
            );
            eprintln!("skipped: {why}");
        })
        .ok()
}

/// A structure or union that `lib/libzfs_core/libzfs_core.abi` declares.
#[derive(Debug)]
pub struct AbiDecl {
    /// Its opening tag, such as `<class-decl name='zfs_cmd' size-in-bits='...' ...>`.
    pub open: String,
    /// Its size in bits.
    pub bits: usize,
    /// Each member's name, with its offset in bits when the declaration gives one.
    pub members: Vec<(String, Option<usize>)>,
}

fn abi_attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let start = line.find(&format!("{name}='"))? + name.len() + 2;
    line[start..].split('\'').next()
}

/// Every structure and union that the text of an `.abi` file declares, nested ones included.
pub fn abi_decls(abi: &str) -> Vec<AbiDecl> {
    let mut done = Vec::new();
    let mut open: Vec<AbiDecl> = Vec::new();
    let mut offset = None;
    let mut in_member = false;
    for line in abi.lines().map(str::trim) {
        if (line.starts_with("<class-decl ") || line.starts_with("<union-decl ")) && !line.ends_with("/>") {
            let bits = abi_attr(line, "size-in-bits").map_or(0, |b| b.parse().unwrap());
            open.push(AbiDecl {
                open: line.to_owned(),
                bits,
                members: Vec::new(),
            });
        } else if line.starts_with("</class-decl>") || line.starts_with("</union-decl>") {
            done.extend(open.pop());
        } else if line.starts_with("<data-member ") {
            in_member = true;
            offset = abi_attr(line, "layout-offset-in-bits").map(|o| o.parse().unwrap());
        } else if line.starts_with("</data-member>") {
            in_member = false;
        } else if in_member && line.starts_with("<var-decl ") {
            let decl = open.last_mut().expect("a member outside a declaration");
            decl.members.push((abi_attr(line, "name").unwrap().to_owned(), offset));
        }
    }
    done
}

/// The one declaration whose opening tag starts with `open`.
pub fn abi_decl<'a>(decls: &'a [AbiDecl], open: &str) -> &'a AbiDecl {
    let mut found = decls.iter().filter(|d| d.open.starts_with(open));
    let decl = found.next().unwrap_or_else(|| panic!("no {open}"));
    assert!(found.next().is_none(), "more than one {open}");
    decl
}

#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct KernelKey {
    pub(crate) name: String,
    pub(crate) data_type: String,
    pub(crate) optional: bool,
}

#[cfg(test)]
pub(crate) fn kernel_keys(ioc: Ioc) -> Option<Vec<KernelKey>> {
    let source = zfs_source("module/zfs/zfs_ioctl.c")?;
    let header = zfs_source("include/sys/fs/zfs.h")?;
    let table = source
        .split("zfs_ioctl_register(")
        .skip(1)
        .map(|call| call.split(");").next().unwrap())
        .map(|call| call.split(',').map(str::trim).collect::<Vec<_>>())
        .find(|args| args.get(1) == Some(&ioc.name()))
        .unwrap_or_else(|| panic!("no registration of {ioc}"))[8]
        .to_owned();
    let body = source
        .split(&format!("zfs_ioc_key_t {table}[] = {{"))
        .nth(1)
        .unwrap_or_else(|| panic!("no {table}"))
        .split("};")
        .next()
        .unwrap();
    let define = |name: &str| define_in(&header, name);
    let keys = body
        .split('{')
        .skip(1)
        .map(|entry| {
            let fields: Vec<&str> = entry.split('}').next().unwrap().split(',').map(str::trim).collect();
            let name = match fields[0].strip_prefix('"') {
                Some(quoted) => quoted.trim_end_matches('"').to_owned(),
                None => define(fields[0]),
            };
            KernelKey {
                name,
                data_type: fields[1].to_owned(),
                optional: fields[2].contains("ZK_OPTIONAL"),
            }
        })
        .collect();
    Some(keys)
}

#[cfg(test)]
pub(crate) fn assert_fits_kernel_table(ioc: Ioc, list: &NvList) {
    use truenas_nvpair::DataType;

    let Some(keys) = kernel_keys(ioc) else {
        return;
    };
    let c_type = |data_type| match data_type {
        DataType::Boolean => "DATA_TYPE_BOOLEAN",
        DataType::BooleanValue => "DATA_TYPE_BOOLEAN_VALUE",
        DataType::Int32 => "DATA_TYPE_INT32",
        DataType::Uint64 => "DATA_TYPE_UINT64",
        DataType::String => "DATA_TYPE_STRING",
        DataType::ByteArray => "DATA_TYPE_BYTE_ARRAY",
        DataType::Nvlist => "DATA_TYPE_NVLIST",
        other => panic!("{other:?} is in no table this crate's ioctls use"),
    };
    for pair in list {
        let name = pair.name_str().unwrap();
        let key = keys
            .iter()
            .find(|key| key.name == name)
            .unwrap_or_else(|| panic!("{ioc} takes no {name}"));
        assert_eq!(c_type(pair.value().data_type()), key.data_type, "{ioc} {name}");
    }
    for key in keys.iter().filter(|key| !key.optional) {
        assert!(list.get(&key.name).is_some(), "{ioc} needs {}", key.name);
    }
}

/// The value that a `#define` of `include/sys/fs/zfs.h` gives `name`, without the quotes of a string.
pub fn zfs_define(name: &str) -> Option<String> {
    Some(define_in(&zfs_source("include/sys/fs/zfs.h")?, name))
}

fn define_in(header: &str, name: &str) -> String {
    header
        .lines()
        .filter_map(|line| line.strip_prefix("#define"))
        .map(|rest| rest.split_whitespace().collect::<Vec<_>>())
        .find(|words| words.first() == Some(&name))
        .unwrap_or_else(|| panic!("no #define {name}"))[1]
        .trim_matches('"')
        .to_owned()
}

/// A list of the pairs, in their order.
pub fn list_of(pairs: &[(&str, NvValue)]) -> NvList {
    let mut list = NvList::new();
    for (name, value) in pairs {
        list.push(name, value.clone()).unwrap();
    }
    list
}

/// A pool configuration whose root vdev has one child, the file vdev at the path.
pub fn file_vdev_root(path: &str) -> NvList {
    let mut leaf = NvList::new();
    leaf.push_string("type", "file").unwrap();
    leaf.push_string("path", path).unwrap();
    let mut root = NvList::new();
    root.push_string("type", "root").unwrap();
    root.push("children", NvValue::NvlistArray(vec![leaf])).unwrap();
    root
}

/// A string value of the text.
pub fn text(value: &str) -> NvValue {
    NvValue::String(std::ffi::CString::new(value).unwrap())
}

/// Runs a program to its end and returns what it printed, failing the test when it fails.
pub fn run(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn root() -> bool {
    run("id", &["-u"]).trim() == "0"
}

/// Whether the test runs as root. A test that needs root skips without it, unless `TRUENAS_RLIBZFS_REQUIRE_ROOT` is
/// set.
pub fn as_root() -> bool {
    if root() {
        return true;
    }
    assert!(
        std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_ROOT").is_none(),
        "TRUENAS_RLIBZFS_REQUIRE_ROOT is set but the test does not run as root"
    );
    eprintln!("skipped: the test needs root");
    false
}

/// Whether the test runs as a user other than root. A test of what other users are refused skips as root, unless
/// `TRUENAS_RLIBZFS_REQUIRE_UNPRIVILEGED` is set.
pub fn as_user() -> bool {
    if !root() {
        return true;
    }
    assert!(
        std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_UNPRIVILEGED").is_none(),
        "TRUENAS_RLIBZFS_REQUIRE_UNPRIVILEGED is set but the test runs as root"
    );
    eprintln!("skipped: the test needs a user other than root");
    false
}

/// Whether `memfd_secret` memory can be had, which every key is held in. A test that needs it skips when it cannot,
/// unless `TRUENAS_RLIBZFS_REQUIRE_SECRETMEM` is set.
pub fn secret_memory() -> bool {
    if truenas_ros::secrets::SecretMem::available() {
        return true;
    }
    assert!(
        std::env::var_os("TRUENAS_RLIBZFS_REQUIRE_SECRETMEM").is_none(),
        "TRUENAS_RLIBZFS_REQUIRE_SECRETMEM is set but memfd_secret is unavailable"
    );
    eprintln!("skipped: memfd_secret is unavailable");
    false
}

/// What lies between `open` and the first `close` after it.
pub fn enum_body<'a>(text: &'a str, open: &str, close: &str) -> &'a str {
    let end = text.find(close).unwrap_or_else(|| panic!("no {close:?}"));
    let start = text[..end]
        .rfind(open)
        .unwrap_or_else(|| panic!("no {open:?} before {close:?}"));
    &text[start + open.len()..end]
}

/// Copies `list` out as `put_nvlist` does (`module/zfs/zfs_ioctl.c`), failing with `ENOMEM` and the size it needs
/// when the buffer is too small.
pub fn put_nvlist(cmd: &mut ZfsCmd, dst: &mut [u8], list: &NvList) -> Result<(), Errno> {
    let packed = list.pack_native().unwrap();
    cmd.zc_nvlist_dst_size = packed.len() as u64;
    cmd.zc_nvlist_dst_filled = 1;
    if packed.len() > dst.len() {
        return Err(Errno::ENOMEM);
    }
    dst[..packed.len()].copy_from_slice(&packed);
    Ok(())
}

/// Copies out as many of `accounts` as fit, as `zfs_ioc_userspace_many` does (`module/zfs/zfs_ioctl.c`), with the
/// bytes written in `zc_nvlist_dst_size`.
pub fn put_user_accounts(cmd: &mut ZfsCmd, dst: &mut [u8], accounts: &[UserAccount]) {
    let mut filled = 0;
    for (slot, account) in dst.as_chunks_mut::<USERACCT_LEN>().0.iter_mut().zip(accounts) {
        slot.fill(0);
        slot[..account.domain.len()].copy_from_slice(account.domain.as_bytes());
        slot[DOMAIN_LEN..DOMAIN_LEN + 4].copy_from_slice(&account.rid.to_ne_bytes());
        slot[DOMAIN_LEN + 8..].copy_from_slice(&account.space.to_ne_bytes());
        filled += USERACCT_LEN;
    }
    cmd.zc_nvlist_dst_size = filled as u64;
}

/// `list` cut down to `max` bytes as the kernel cuts the output of an ioctl registered with `smush_outnvlist`
/// (`nvlist_smush`, `module/zfs/zfs_ioctl.c`). Pairs go from the end and `N_MORE_ERRORS` counts them. Under 1024
/// bytes it fails with `ENOMEM`, where the kernel copies out no list.
pub fn smush(list: &NvList, max: usize) -> Result<NvList, Errno> {
    if list.packed_size().unwrap() <= max {
        return Ok(list.clone());
    }
    if max < 1024 {
        return Err(Errno::ENOMEM);
    }
    let pairs: Vec<_> = list.iter().collect();
    (0..pairs.len())
        .rev()
        .map(|keep| {
            let mut cut = NvList::with_flags(list.flags());
            for pair in &pairs[..keep] {
                cut.add_bytes(pair.name().to_bytes(), pair.value().clone()).unwrap();
            }
            let gone = i32::try_from(pairs.len() - keep).unwrap();
            cut.push(crate::error::N_MORE_ERRORS, NvValue::Int32(gone)).unwrap();
            cut
        })
        .find(|cut| cut.packed_size().unwrap() <= max)
        .ok_or(Errno::ENOMEM)
}

/// The name in `zc_name`.
pub fn name(cmd: &ZfsCmd) -> String {
    call::string(Ioc::ObjsetStats, &cmd.zc_name).unwrap()
}

/// The string in `zc_value`.
pub fn value(cmd: &ZfsCmd) -> String {
    call::string(Ioc::ObjsetStats, &cmd.zc_value).unwrap()
}

/// The `zc_flags` in the union with `zc_inject_record`.
pub fn flags(cmd: &ZfsCmd) -> u32 {
    cmd.flags()
}

/// Puts `name` in `zc_name`, as the list ioctls return the name of each item.
pub fn set_name(cmd: &mut ZfsCmd, name: &str) {
    call::set_name(cmd, name).unwrap();
}

pub(crate) fn fake_kernel(
    f: impl Fn(Ioc, &mut ZfsCmd, &[u8], &mut [u8]) -> Result<(), Errno> + Send + Sync + 'static,
) -> Kernel {
    Kernel::Fake(Box::new(move |ioc, cmd, src, dst| {
        crate::kernel::sys::buffers(ioc, cmd, src, dst);
        f(ioc, cmd, src, dst)
    }))
}

/// A device whose ioctls `f` answers, with the input list, the structure the kernel would copy in, and the output
/// buffer. The structure points at the two buffers as the device's own ioctl does.
pub fn fake(f: impl Fn(Ioc, &mut ZfsCmd, &[u8], &mut [u8]) -> Result<(), Errno> + Send + Sync + 'static) -> ZfsDevice {
    ZfsDevice::fake(fake_kernel(f))
}

/// Gives a fake device a module with this pool feature and no other, until the directory that it returns is dropped.
pub fn support_only(device: &mut ZfsDevice, guid: &str, name: &str) -> TempDir {
    let module = truenas_ros::tempdir().expect("a directory");
    let feature = module.path().join("features.pool").join(guid);
    std::fs::create_dir_all(&feature).expect("the feature's directory");
    for (attr, value) in [
        ("uname", name),
        ("description", "Its description."),
        ("readonly_compatible", "0"),
        ("required_for_mos", "0"),
        ("activate_on_enable", "0"),
        ("per_dataset", "0"),
    ] {
        std::fs::write(feature.join(attr), format!("{value}\n")).expect("the feature's file");
    }
    device.module = ModuleDir::open(module.path()).expect("the directory opens");
    module
}

#[cfg(test)]
pub(crate) type Sent = std::sync::Arc<std::sync::Mutex<Vec<(Ioc, String, NvList)>>>;

#[cfg(test)]
pub(crate) fn recording(
    answer: impl Fn(Ioc, &mut ZfsCmd, &mut [u8]) -> Result<(), Errno> + Send + Sync + 'static,
) -> (ZfsDevice, Sent) {
    let sent = Sent::default();
    let seen = std::sync::Arc::clone(&sent);
    let dev = fake(move |ioc, cmd, src, dst| {
        seen.lock()
            .unwrap()
            .push((ioc, name(cmd), NvList::unpack(src).unwrap()));
        answer(ioc, cmd, dst)
    });
    (dev, sent)
}

/// A device on the loaded module's sysfs directory, whatever its release, that needs no `/dev/zfs` and fails every
/// ioctl with `ENODEV`.
///
/// # Errors
///
/// [`Error::NoModule`](crate::Error::NoModule) when the module is not loaded.
pub fn sysfs_only() -> Result<ZfsDevice, crate::Error> {
    let module = ModuleDir::open(std::path::Path::new(MODULE_DIR))?;
    let version = crate::kernel::abi::module_version(&module, false)?;
    Ok(ZfsDevice::new(
        Kernel::Fake(Box::new(|_, _, _, _| Err(Errno(19)))),
        module,
        version,
    ))
}
