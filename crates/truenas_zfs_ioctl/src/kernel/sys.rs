// SPDX-FileCopyrightText: 2026 iXsystems, Inc, DBA TrueNAS
// SPDX-License-Identifier: MIT

use std::alloc::Layout;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::path::Path;

use truenas_ros::libc;

use crate::device::ZfsDevice;
use crate::error::{Errno, Error};
use crate::kernel::cmd::ZfsCmd;
use crate::kernel::ioc::Ioc;
use crate::kernel::sysfs::MODULE_DIR;

const DEVICE: &str = "/dev/zfs";

#[derive(Debug)]
pub(crate) struct Device(File);

impl Device {
    pub(crate) fn open() -> Result<Self, Error> {
        File::open(DEVICE).map(Self).map_err(|source| Error::Open {
            path: DEVICE.into(),
            source,
        })
    }

    /// One end of a pipe, whose inode tells it from every other open file.
    #[cfg(any(test, feature = "__testing"))]
    pub(crate) fn fake() -> Self {
        let (reader, _) = io::pipe().expect("a pipe");
        Self(File::from(std::os::fd::OwnedFd::from(reader)))
    }

    pub(crate) fn fd(&self) -> i32 {
        self.0.as_raw_fd()
    }
}

impl AsFd for Device {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl Device {
    pub(crate) fn ioctl(&self, ioc: Ioc, cmd: &mut ZfsCmd, src: &[u8], dst: &mut [u8]) -> Result<(), Errno> {
        buffers(ioc, cmd, src, dst);
        // SAFETY: the kernel copies `cmd` in and back out whole (`zfsdev_ioctl`, `module/os/linux/zfs/zfs_ioctl_os.c`),
        // and the size asserts in `cmd.rs` hold it to the 2.4 `zfs_cmd_t`. Of the addresses in it `buffers` sets only
        // the input, configuration and output lists and the history buffer, each within its slice and with the length
        // of its part. The kernel reads at most `zc_nvlist_src_size` bytes of the input list and
        // `zc_nvlist_conf_size` of the configuration, and writes at most `zc_nvlist_dst_size` bytes of the output
        // list (`get_nvlist` and `put_nvlist`, `module/zfs/zfs_ioctl.c`), at most `zc_history_len` bytes of the
        // history (`zfs_ioc_pool_get_history`), and at most `zc_nvlist_dst_size` bookmarks of the error log, which
        // `buffers` counts in 32-byte bookmarks (`copyout_entry`, `module/zfs/spa_errlog.c`). A message to log is
        // read up to its first NUL (`history_str_get`), and `buffers` passes one only when its slice ends in a NUL.
        // Both slices stay borrowed until the call returns.
        let rc = unsafe {
            libc::ioctl(
                self.0.as_raw_fd(),
                libc::Ioctl::from(ioc.number()),
                std::ptr::from_mut(cmd),
            )
        };
        if rc == 0 { Ok(()) } else { Err(last_errno()) }
    }
}

pub(crate) const BOOKMARK_SIZE: usize = 32;

/// For `ZFS_IOC_POOL_DESTROY` and `ZFS_IOC_POOL_EXPORT`, `src` holds the NUL-terminated message to log, which goes in
/// `zc_history` (`history_str_get`, `module/zfs/zfs_ioctl.c`).
pub(crate) fn buffers(ioc: Ioc, cmd: &mut ZfsCmd, src: &[u8], dst: &mut [u8]) {
    let (conf, src) = match ioc {
        Ioc::PoolCreate | Ioc::PoolImport | Ioc::PoolTryimport | Ioc::VdevAdd | Ioc::VdevAttach => {
            src.split_at(usize::try_from(cmd.zc_nvlist_conf_size).map_or(src.len(), |n| n.min(src.len())))
        }
        _ => (&[][..], src),
    };
    cmd.zc_nvlist_conf = address(conf.as_ptr(), conf.len());
    cmd.zc_nvlist_conf_size = conf.len() as u64;
    let (src, message) = match ioc {
        Ioc::PoolDestroy | Ioc::PoolExport if src.last() == Some(&0) => (&[][..], src),
        Ioc::PoolDestroy | Ioc::PoolExport => (&[][..], &[][..]),
        _ => (src, &[][..]),
    };
    cmd.zc_nvlist_src = address(src.as_ptr(), src.len());
    cmd.zc_nvlist_src_size = src.len() as u64;
    let dst_address = address(dst.as_mut_ptr().cast_const(), dst.len());
    match ioc {
        Ioc::PoolGetHistory => {
            cmd.zc_history = dst_address;
            cmd.zc_history_len = dst.len() as u64;
            cmd.zc_nvlist_dst = 0;
            cmd.zc_nvlist_dst_size = 0;
        }
        Ioc::ErrorLog => {
            cmd.zc_history = 0;
            cmd.zc_nvlist_dst = dst_address;
            cmd.zc_nvlist_dst_size = (dst.len() / BOOKMARK_SIZE) as u64;
        }
        _ => {
            cmd.zc_history = address(message.as_ptr(), message.len());
            cmd.zc_nvlist_dst = dst_address;
            cmd.zc_nvlist_dst_size = dst.len() as u64;
        }
    }
}

/// A large buffer comes from `alloc_zeroed` as fresh pages, so only the pages the kernel writes into are committed.
/// Filling a reserved buffer with zeroes would commit every page.
pub(crate) fn zeroed(len: usize) -> Option<Vec<u8>> {
    let layout = Layout::array::<u8>(len).ok()?;
    if len == 0 {
        return Some(Vec::new());
    }
    // SAFETY: `layout` is not zero-sized.
    let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
    if ptr.is_null() {
        return None;
    }
    // SAFETY: `ptr` holds `len` zero bytes, allocated by the global allocator with the layout of a `Vec<u8>` whose
    // capacity is `len`.
    Some(unsafe { Vec::from_raw_parts(ptr, len, len) })
}

fn address(ptr: *const u8, len: usize) -> u64 {
    if len == 0 { 0 } else { ptr.expose_provenance() as u64 }
}

/// A descriptor of its own for the open file of descriptor `fd`, as the kernel finds the file of a descriptor that
/// an ioctl names, for a fake kernel to read and write streams through.
#[cfg(any(test, feature = "__testing"))]
pub fn file_of(fd: i32) -> io::Result<File> {
    if fd < 0 {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    // SAFETY: the descriptor is borrowed only to duplicate it, while the ioctl that names it is under way, which the
    // caller of the fake kernel keeps it open for.
    let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
    borrowed.try_clone_to_owned().map(File::from)
}

/// Sets the capacity of `pipe` to `size` bytes, which the kernel rounds up to a power of two pages, and returns the
/// capacity it then has (`F_SETPIPE_SZ`, `pipe_set_size` in `fs/pipe.c`). Resize a pipe only while it is empty: the
/// kernel can leave a writer asleep on one resized while it holds data (kernel bug 212295), which is why libzfs
/// resizes none unless `ZFS_SET_PIPE_MAX` is set (`max_pipe_buffer`, `lib/libzfs_core/libzfs_core.c`).
///
/// # Errors
///
/// `EPERM` past `fs.pipe-max-size`, 1 MiB by default, without `CAP_SYS_RESOURCE`, or past what the user's pipes may
/// hold, `EBUSY` for a pipe that holds more than `size` allows, `EINVAL` for a size the kernel cannot round, and
/// `EBADF` for a descriptor that is not a pipe.
pub fn set_pipe_size(pipe: BorrowedFd<'_>, size: usize) -> Result<usize, Errno> {
    let size = libc::c_int::try_from(size).map_err(|_| Errno::EINVAL)?;
    // SAFETY: `F_SETPIPE_SZ` takes an integer and touches no memory of the caller's, and `pipe` stays open while
    // borrowed.
    let rc = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, size) };
    usize::try_from(rc).map_err(|_| last_errno())
}

/// Blocks `SIGPIPE` on the calling thread, so that a write it makes to a pipe or socket that no one reads fails with
/// `EPIPE` and does not end the process, as the signal does by default. The kernel sends the signal to the thread
/// that wrote (`anon_pipe_write` in `fs/pipe.c`), and drops it when that thread exits, so a thread of the caller's own
/// that writes a stream can block it and leave the rest of the process as it was.
///
/// # Errors
///
/// The error of `pthread_sigmask`.
pub fn block_broken_pipe() -> Result<(), Errno> {
    // SAFETY: `sigset_t` is plain data, for which zeros are valid, and `sigemptyset` empties it before it is used.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: each call is given the set, which outlives them, and the old mask may be null.
    let rc = unsafe {
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut())
    };
    if rc == 0 { Ok(()) } else { Err(Errno(rc)) }
}

/// Moves what the pipe `from` holds to the pipe `to` without copying it (`splice`), until `from` has no writer
/// and nothing left, and returns how many bytes it moved. Before each move it waits, with `poll`, for `from` to
/// hold something or for `to` to have room, and it stops as soon as `stop` can be read.
///
/// # Errors
///
/// `ECANCELED` once `stop` can be read. `EPIPE` once `to` has no reader, with `SIGPIPE` sent to the calling thread
/// unless it blocks it, as [`block_broken_pipe`] does. Otherwise the error of `poll` or `splice`, such as `EINVAL`
/// when either is not a pipe.
pub fn relay(from: BorrowedFd<'_>, to: BorrowedFd<'_>, stop: BorrowedFd<'_>) -> Result<u64, Errno> {
    const MOST: usize = 1 << 30;
    let mut moved = 0;
    let mut waiting = (from.as_raw_fd(), libc::POLLIN);
    loop {
        let mut fds = [
            libc::pollfd {
                fd: stop.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: waiting.0,
                events: waiting.1,
                revents: 0,
            },
        ];
        // SAFETY: the array outlives the call and holds the two entries it is said to.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
            match last_errno() {
                Errno::EINTR => continue,
                e => return Err(e),
            }
        }
        if fds[0].revents != 0 {
            return Err(Errno::ECANCELED);
        }
        // SAFETY: null offsets move from and to each pipe's own position, and no memory of the caller's is touched.
        let rc = unsafe {
            libc::splice(
                from.as_raw_fd(),
                std::ptr::null_mut(),
                to.as_raw_fd(),
                std::ptr::null_mut(),
                MOST,
                libc::SPLICE_F_MOVE | libc::SPLICE_F_NONBLOCK,
            )
        };
        match usize::try_from(rc) {
            Ok(0) => return Ok(moved),
            Ok(n) => {
                moved += n as u64;
                waiting = (from.as_raw_fd(), libc::POLLIN);
            }
            Err(_) => match last_errno() {
                Errno::EAGAIN if waiting.0 == from.as_raw_fd() => waiting = (to.as_raw_fd(), libc::POLLOUT),
                Errno::EAGAIN => waiting = (from.as_raw_fd(), libc::POLLIN),
                Errno::EINTR => {}
                e => return Err(e),
            },
        }
    }
}

fn last_errno() -> Errno {
    Errno(io::Error::last_os_error().raw_os_error().unwrap_or(0))
}

/// Whether the calling thread blocks `SIGPIPE`, as [`block_broken_pipe`] leaves it, for a fake kernel to tell how
/// the thread that sends is set up.
#[cfg(any(test, feature = "__testing"))]
pub fn broken_pipe_blocked() -> bool {
    // SAFETY: `sigset_t` is plain data, for which zeros are valid, and `pthread_sigmask` overwrites it.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: a null new set changes nothing, and the set written outlives the call.
    let rc = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut set) };
    // SAFETY: the set holds the mask the call wrote.
    rc == 0 && unsafe { libc::sigismember(&set, libc::SIGPIPE) } == 1
}

/// The capacity of the pipe of descriptor `fd` (`F_GETPIPE_SZ`), for a fake kernel to tell what a stream went
/// through.
#[cfg(any(test, feature = "__testing"))]
pub fn pipe_size_of(fd: i32) -> io::Result<usize> {
    let file = file_of(fd)?;
    // SAFETY: `F_GETPIPE_SZ` takes no argument and touches no memory, and `file` stays open for the call.
    let rc = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPIPE_SZ) };
    usize::try_from(rc).map_err(|_| io::Error::last_os_error())
}

/// Whether the page that holds `addr` is `memfd_secret` memory, which the kernel will not fault in through
/// `get_user_pages`, so that `madvise(MADV_POPULATE_READ)` fails with `EINVAL`, where it faults in a heap or stack
/// page and fails with `ENOMEM` for an address with no mapping (`madvise_populate`, `mm/madvise.c`).
#[cfg(any(test, feature = "__testing"))]
pub fn in_secret_memory(addr: usize) -> bool {
    // SAFETY: `sysconf` reads no memory of the caller's.
    let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap_or(4096);
    // SAFETY: populating a range only faults its pages in, and the range is the one page that holds `addr`.
    let rc = unsafe {
        libc::madvise(
            (addr & !(page - 1)) as *mut libc::c_void,
            page,
            libc::MADV_POPULATE_READ,
        )
    };
    rc < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL)
}

/// Copies `len` bytes of this process's memory at `addr`, which may be stack no frame holds any more, as the
/// kernel copies another process's (`process_vm_readv`), so that no Rust reference is made to it. It is inlined, so
/// that it puts no frame of its own on the stack it reads.
#[cfg(any(test, feature = "__testing"))]
#[inline(always)]
pub fn own_memory(addr: usize, len: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    let local = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: len,
    };
    let remote = libc::iovec {
        iov_base: addr as *mut libc::c_void,
        iov_len: len,
    };
    // SAFETY: both vectors describe `len` bytes, the local one in `buf`, and the kernel copies the remote one, failing
    // with `EFAULT` where it is not mapped.
    let read = unsafe { libc::process_vm_readv(libc::getpid(), &local, 1, &remote, 1, 0) };
    match usize::try_from(read) {
        Ok(read) if read == len => Ok(buf),
        Ok(_) => Err(io::Error::from_raw_os_error(libc::EFAULT)),
        Err(_) => Err(io::Error::last_os_error()),
    }
}

pub(crate) fn kernel_release() -> String {
    // SAFETY: `utsname` holds only arrays of `c_char`, for which zeros are valid.
    let mut uts: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: `uname` writes only within the structure it is given, which outlives the call.
    if unsafe { libc::uname(&mut uts) } != 0 {
        return String::new();
    }
    uts.release
        .iter()
        .map(|c| c.to_ne_bytes()[0])
        .take_while(|&b| b != 0)
        .map(char::from)
        .collect()
}

impl ZfsDevice {
    /// Opens `/dev/zfs` whatever release the loaded module is, as [`ZfsDevice::open`] does for a ZFS 2.4 release.
    ///
    /// # Safety
    ///
    /// The loaded module's `zfs_cmd_t` and `dmu_objset_stats_t` must have the size and layout they have in ZFS 2.4.
    /// The kernel copies `zfs_cmd_t` back out at its own size, so a larger one overwrites the memory after the
    /// structure this crate passes.
    ///
    /// # Errors
    ///
    /// As for [`ZfsDevice::open`], except that the module's release is not checked.
    pub unsafe fn open_unchecked() -> Result<Self, Error> {
        Self::open_on(&kernel_release(), Path::new(MODULE_DIR), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pipe_has_the_size_the_kernel_rounds_it_to_and_what_is_no_pipe_is_refused() {
        let (reader, writer) = io::pipe().unwrap();
        assert_eq!(set_pipe_size(writer.as_fd(), 600_000), Ok(1 << 20));
        assert_eq!(pipe_size_of(reader.as_raw_fd()).unwrap(), 1 << 20);
        assert_eq!(set_pipe_size(writer.as_fd(), (1 << 32) + 4096), Err(Errno::EINVAL));
        let null = File::open("/dev/null").unwrap();
        assert_eq!(set_pipe_size(null.as_fd(), 1 << 20), Err(Errno::EBADF));
    }

    #[test]
    fn the_secret_memory_probe_tells_secret_memory_from_the_heap_the_stack_and_no_mapping() {
        if !crate::testing::secret_memory() {
            return;
        }
        let secret = truenas_ros::secrets::SecretMem::with_capacity(64).unwrap();
        assert!(in_secret_memory(secret.as_slice().as_ptr() as usize));
        let heap = Box::new([1u8; 64]);
        let stack = [1u8; 64];
        for addr in [
            heap.as_ptr() as usize,
            std::hint::black_box(&stack).as_ptr() as usize,
            0x1000,
        ] {
            assert!(!in_secret_memory(addr), "{addr:#x}");
        }
    }

    #[test]
    fn a_thread_that_blocks_the_broken_pipe_signal_has_it_blocked() {
        std::thread::spawn(|| {
            assert!(!broken_pipe_blocked());
            block_broken_pipe().unwrap();
            assert!(broken_pipe_blocked());
        })
        .join()
        .unwrap();
    }

    fn in_time<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (done, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || done.send(f()));
        answer
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("an answer within 30 s")
    }

    #[test]
    fn a_relay_moves_all_a_pipe_holds_until_its_writer_is_gone_as_the_reader_makes_room() {
        use std::io::{Read, Write};
        let (from, mut into) = io::pipe().unwrap();
        let (mut out, to) = io::pipe().unwrap();
        let (stop, _signal) = io::pipe().unwrap();
        let data: Vec<u8> = (0..1 << 20).map(|i: u32| (i % 251) as u8).collect();
        let written = data.clone();
        std::thread::spawn(move || into.write_all(&written).unwrap());
        let reader = std::thread::spawn(move || {
            let mut got = Vec::new();
            out.read_to_end(&mut got).unwrap();
            got
        });
        let moved = in_time(move || relay(from.as_fd(), to.as_fd(), stop.as_fd()));
        assert_eq!(moved, Ok(data.len() as u64));
        assert!(reader.join().unwrap() == data);
    }

    #[test]
    fn a_relay_stops_once_its_stop_can_be_read_with_data_to_move_or_while_it_waits_for_room() {
        use std::io::{Read, Write};
        let (from, mut into) = io::pipe().unwrap();
        let (mut out, to) = io::pipe().unwrap();
        let (stop, mut signal) = io::pipe().unwrap();
        into.write_all(b"held").unwrap();
        signal.write_all(&[1]).unwrap();
        let (from, stopped) = in_time(move || {
            let stopped = relay(from.as_fd(), to.as_fd(), stop.as_fd());
            (from, stopped)
        });
        assert_eq!(stopped, Err(Errno::ECANCELED));
        let mut got = Vec::new();
        out.read_to_end(&mut got).unwrap();
        assert_eq!(got, b"");

        let (_out, mut to) = io::pipe().unwrap();
        to.write_all(&vec![0; pipe_size_of(to.as_raw_fd()).unwrap()]).unwrap();
        let (stop, mut signal) = io::pipe().unwrap();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            signal.write_all(&[1]).unwrap();
        });
        let stopped = in_time(move || relay(from.as_fd(), to.as_fd(), stop.as_fd()));
        assert_eq!(stopped, Err(Errno::ECANCELED));
    }

    #[test]
    fn a_relay_to_a_pipe_no_one_reads_fails_with_a_broken_pipe() {
        use std::io::Write;
        let (from, mut into) = io::pipe().unwrap();
        let (out, to) = io::pipe().unwrap();
        let (stop, _signal) = io::pipe().unwrap();
        into.write_all(b"lost").unwrap();
        drop(out);
        let moved = in_time(move || {
            block_broken_pipe().unwrap();
            relay(from.as_fd(), to.as_fd(), stop.as_fd())
        });
        assert_eq!(moved, Err(Errno::EPIPE));
    }

    #[test]
    fn the_kernel_release_is_the_one_uname_prints() {
        let printed = std::process::Command::new("uname").arg("-r").output().unwrap();
        assert!(printed.status.success());
        assert_eq!(kernel_release(), String::from_utf8(printed.stdout).unwrap().trim_end());
    }
}
