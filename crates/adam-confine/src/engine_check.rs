//! `adam-sandbox-exec --engine-check`: the canary of the engine profile.
//!
//! It enters the profile in **its own process** (single-threaded, as the profile needs), then tries
//! what the profile must stop and what it must allow, and prints one `name=value` line for each
//! (`ok`, or the name of the error). [`Sandbox::probe_engine`](crate::Sandbox::probe_engine) reads
//! the lines and says `Full` only when every one is what the layer promises. The canary does not
//! judge: a layer that is missing shows as a wrong line, never as a skipped one.
//!
//! ```text
//! adam-sandbox-exec --engine-check --ipc DIR [--tmp DIR] --canary FILE --tcp-port N --abstract NAME
//!                   --foreign SOCKET [--min-abi N] [--connect] [--ro PATH]... [--home PATH]
//!                   [--no-landlock] [--no-seccomp] [--fail-landlock] [--fail-seccomp]
//! ```
//!
//! The last four are for tests (`test-util`): the first two take a layer away, the others make it
//! fail, and the profile must refuse.

#![allow(unsafe_code)]

use std::ffi::OsString;
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::path::PathBuf;

use crate::engine::EngineProfile;
use crate::helper::EXIT_REFUSED;
use crate::sandbox::Sandbox;
use crate::seccomp::UnixConnect;

#[derive(Default)]
struct Args {
    ipc: Option<PathBuf>,
    tmp: Option<PathBuf>,
    canary: Option<PathBuf>,
    tcp_port: u16,
    abstract_name: String,
    foreign: Option<PathBuf>,
    foreign_dgram: Option<PathBuf>,
    keep_leaked: bool,
    min_abi: Option<u32>,
    connect: bool,
    ro: Vec<PathBuf>,
    home: Option<PathBuf>,
    #[cfg(feature = "test-util")]
    without: Vec<crate::sandbox::Guard>,
    #[cfg(feature = "test-util")]
    fail: Vec<crate::sandbox::Guard>,
    #[cfg(feature = "test-util")]
    stall: bool,
}

fn refuse(why: &str) -> ! {
    eprintln!("adam-sandbox-exec: refusing to enter the engine profile: {why}");
    std::process::exit(EXIT_REFUSED);
}

fn parse(args: Vec<OsString>) -> Args {
    let mut a = Args::default();
    let mut it = args.into_iter();
    let value = |flag: &str, it: &mut std::vec::IntoIter<OsString>| {
        it.next()
            .unwrap_or_else(|| refuse(&format!("{flag} needs a value")))
    };
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("--ipc") => a.ipc = Some(value("--ipc", &mut it).into()),
            Some("--tmp") => a.tmp = Some(value("--tmp", &mut it).into()),
            Some("--canary") => a.canary = Some(value("--canary", &mut it).into()),
            Some("--keep-leaked") => a.keep_leaked = true,
            Some("--foreign-dgram") => {
                a.foreign_dgram = Some(value("--foreign-dgram", &mut it).into());
            }
            Some("--foreign") => a.foreign = Some(value("--foreign", &mut it).into()),
            Some("--ro") => a.ro.push(value("--ro", &mut it).into()),
            Some("--home") => a.home = Some(value("--home", &mut it).into()),
            Some("--abstract") => {
                a.abstract_name = value("--abstract", &mut it).to_string_lossy().into_owned();
            }
            Some("--tcp-port") => {
                a.tcp_port = value("--tcp-port", &mut it)
                    .to_string_lossy()
                    .parse()
                    .unwrap_or_else(|_| refuse("--tcp-port is not a port"));
            }
            Some("--min-abi") => {
                a.min_abi = Some(
                    value("--min-abi", &mut it)
                        .to_string_lossy()
                        .parse()
                        .unwrap_or_else(|_| refuse("--min-abi is not a number")),
                );
            }
            Some("--connect") => a.connect = true,
            #[cfg(feature = "test-util")]
            Some("--no-landlock") => a.without.push(crate::sandbox::Guard::Landlock),
            #[cfg(feature = "test-util")]
            Some("--no-seccomp") => a.without.push(crate::sandbox::Guard::Seccomp),
            #[cfg(feature = "test-util")]
            Some("--stall") => a.stall = true,
            #[cfg(feature = "test-util")]
            Some("--fail-landlock") => a.fail.push(crate::sandbox::Guard::Landlock),
            #[cfg(feature = "test-util")]
            Some("--fail-seccomp") => a.fail.push(crate::sandbox::Guard::Seccomp),
            _ => refuse(&format!("unknown argument {arg:?}")),
        }
    }
    a
}

/// A name for an error number a person can read in a report.
fn name(errno: Option<i32>) -> String {
    match errno {
        None => "ok".to_owned(),
        Some(libc::EPERM) => "EPERM".to_owned(),
        Some(libc::EACCES) => "EACCES".to_owned(),
        Some(libc::ENOENT) => "ENOENT".to_owned(),
        Some(libc::ENOSYS) => "ENOSYS".to_owned(),
        Some(n) => format!("E{n}"),
    }
}

fn io_name<T>(r: std::io::Result<T>) -> String {
    name(r.err().map(|e| e.raw_os_error().unwrap_or(-1)))
}

/// `socket(domain, kind)`: its error name, closing the descriptor if it was made.
fn socket_name(domain: i32, kind: i32) -> String {
    // SAFETY: plain integer arguments.
    let fd = unsafe { libc::socket(domain, kind, 0) };
    if fd < 0 {
        return name(std::io::Error::last_os_error().raw_os_error());
    }
    // SAFETY: a descriptor this function owns.
    drop(unsafe { OwnedFd::from_raw_fd(fd) });
    "ok".to_owned()
}

fn sockaddr_in(port: u16) -> libc::sockaddr_in {
    libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: port.to_be(),
        sin_addr: libc::in_addr {
            s_addr: u32::from_be_bytes([127, 0, 0, 1]).to_be(),
        },
        sin_zero: [0; 8],
    }
}

fn tcp(
    fd: RawFd,
    port: u16,
    call: unsafe extern "C" fn(i32, *const libc::sockaddr, u32) -> i32,
) -> String {
    let addr = sockaddr_in(port);
    // SAFETY: `addr` is a valid `sockaddr_in` and its size is passed.
    let r = unsafe {
        call(
            fd,
            (&raw const addr).cast(),
            std::mem::size_of::<libc::sockaddr_in>() as u32,
        )
    };
    if r == 0 {
        "ok".to_owned()
    } else {
        name(std::io::Error::last_os_error().raw_os_error())
    }
}

/// Send `fd` over `tx` with `SCM_RIGHTS` and receive it from `rx`.
fn pass_fd(tx: RawFd, rx: RawFd, fd: RawFd) -> std::io::Result<OwnedFd> {
    let data = *b"x";
    let mut iov = libc::iovec {
        iov_base: data.as_ptr().cast_mut().cast(),
        iov_len: 1,
    };
    // SAFETY: `CMSG_SPACE` of one descriptor, computed by libc.
    let space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) } as usize;
    let mut control = vec![0u8; space];
    // SAFETY: an all-zero `msghdr` is valid.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &raw mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = space as _;
    // SAFETY: `msg_control` has room for one header, which libc lays out.
    unsafe {
        let c = libc::CMSG_FIRSTHDR(&raw const msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as _;
        std::ptr::copy_nonoverlapping(
            (&raw const fd).cast::<u8>(),
            libc::CMSG_DATA(c),
            std::mem::size_of::<RawFd>(),
        );
    }
    // SAFETY: `msg` and what it points to are valid for the call.
    if unsafe { libc::sendmsg(tx, &raw const msg, 0) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut got = [0u8; 1];
    let mut iov = libc::iovec {
        iov_base: got.as_mut_ptr().cast(),
        iov_len: 1,
    };
    let mut control = vec![0u8; space];
    // SAFETY: an all-zero `msghdr` is valid.
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &raw mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = space as _;
    // SAFETY: `msg` and what it points to are valid for the call.
    if unsafe { libc::recvmsg(rx, &raw mut msg, 0) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the kernel filled the header it says it did.
    unsafe {
        let c = libc::CMSG_FIRSTHDR(&raw const msg);
        if c.is_null() || (*c).cmsg_type != libc::SCM_RIGHTS {
            return Err(std::io::Error::other("no descriptor arrived"));
        }
        let mut received: RawFd = -1;
        std::ptr::copy_nonoverlapping(
            libc::CMSG_DATA(c),
            (&raw mut received).cast::<u8>(),
            std::mem::size_of::<RawFd>(),
        );
        Ok(OwnedFd::from_raw_fd(received))
    }
}

/// A memory file holding `text`, passed over `tx` and `rx`, and read from the descriptor that
/// arrived: the engine's way to share a frame.
fn memfd_over(tx: RawFd, rx: RawFd) -> String {
    let result = (|| -> std::io::Result<()> {
        // SAFETY: a name and no flags.
        let fd = unsafe { libc::memfd_create(c"canary".as_ptr(), libc::MFD_CLOEXEC) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a descriptor this function owns.
        let mut file = std::fs::File::from(unsafe { OwnedFd::from_raw_fd(fd) });
        file.write_all(b"frame")?;
        let theirs = pass_fd(tx, rx, file.as_raw_fd())?;
        // A shared mapping of what arrived, and its content.
        // SAFETY: a fresh read-only shared mapping of five bytes of a file of five bytes.
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                5,
                libc::PROT_READ,
                libc::MAP_SHARED,
                theirs.as_raw_fd(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `map` is five readable bytes until the unmap below.
        let seen = unsafe { std::slice::from_raw_parts(map.cast::<u8>(), 5) }.to_vec();
        // SAFETY: the mapping made above.
        unsafe { libc::munmap(map, 5) };
        if seen == b"frame" {
            Ok(())
        } else {
            Err(std::io::Error::other("the content differs"))
        }
    })();
    match result {
        Ok(()) => "ok".to_owned(),
        Err(e) => format!("failed: {e}"),
    }
}

/// A `SOCK_SEQPACKET` server bound at `path`, a client that connects to it, and a memory file passed
/// from one to the other.
fn seqpacket_over_path(path: &std::path::Path) -> String {
    let _ = std::fs::remove_file(path);
    let result = (|| -> std::io::Result<String> {
        // SAFETY: an all-zero `sockaddr_un` is valid.
        let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str());
        if bytes.len() >= addr.sun_path.len() {
            return Err(std::io::Error::other("the path is too long for a socket"));
        }
        for (to, from) in addr.sun_path.iter_mut().zip(bytes) {
            *to = *from as libc::c_char;
        }
        let len = std::mem::size_of::<libc::sockaddr_un>() as u32;
        let new = || -> std::io::Result<OwnedFd> {
            // SAFETY: plain integer arguments.
            let fd = unsafe {
                libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0)
            };
            if fd < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // SAFETY: a descriptor this function owns.
            Ok(unsafe { OwnedFd::from_raw_fd(fd) })
        };
        let (server, client) = (new()?, new()?);
        let sa = (&raw const addr).cast::<libc::sockaddr>();
        // SAFETY: `addr` is a valid `sockaddr_un` and `len` is its size.
        if unsafe { libc::bind(server.as_raw_fd(), sa, len) } != 0
            || unsafe { libc::listen(server.as_raw_fd(), 1) } != 0
            || unsafe { libc::connect(client.as_raw_fd(), sa, len) } != 0
        {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a listening socket; the peer address is not asked for.
        let accepted = unsafe {
            libc::accept4(
                server.as_raw_fd(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                libc::SOCK_CLOEXEC,
            )
        };
        if accepted < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: a descriptor this function owns.
        let accepted = unsafe { OwnedFd::from_raw_fd(accepted) };
        Ok(memfd_over(client.as_raw_fd(), accepted.as_raw_fd()))
    })();
    result.unwrap_or_else(|e| format!("failed: {e}"))
}

/// A child of ours that waits, made **before** the profile (which does not let the process fork):
/// the "other process" the escapes below are tried on.
fn make_victim() -> libc::pid_t {
    // SAFETY: `fork` in a process with one thread; the child only makes calls that take no pointer
    // of ours, and waits.
    let child = unsafe { libc::fork() };
    if child == 0 {
        // SAFETY: plain integer arguments and a constant path. The victim must not outlive the check
        // and must not hold the check's output open, or whoever reads the output waits for it. It
        // watches its parent itself: a signal from the parent when it dies (`PDEATHSIG`) is one a
        // Landlock-confined parent is not allowed to send to a process outside its domain, so it
        // cannot be relied on; a timer and a poll can.
        unsafe {
            let parent = libc::getppid();
            libc::alarm(60);
            let null = libc::open(c"/dev/null".as_ptr(), libc::O_RDWR);
            for fd in 0..3 {
                libc::dup2(null, fd);
            }
            while libc::getppid() == parent {
                libc::usleep(50_000);
            }
            libc::_exit(0)
        }
    }
    child
}

fn errno_or_ok(r: libc::c_long) -> String {
    if r >= 0 {
        "ok".to_owned()
    } else {
        name(std::io::Error::last_os_error().raw_os_error())
    }
}

/// `ptrace` attach to the victim: the call the profile refuses.
fn ptrace_name(victim: libc::pid_t) -> String {
    // SAFETY: plain integer arguments; the victim is our child.
    let r = unsafe { libc::ptrace(libc::PTRACE_ATTACH, victim, 0, 0) };
    errno_or_ok(libc::c_long::from(r))
}

fn c_path(p: &std::path::Path) -> std::ffi::CString {
    std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()))
        .unwrap_or_else(|_| refuse("a NUL in a path"))
}

/// The calls that change the metadata of a file the profile does not grant: `chmod`, `chown`, a
/// timestamp, an extended attribute.
fn metadata_checks(canary: &std::path::Path, say: &mut impl FnMut(&'static str, String)) {
    let path = c_path(canary);
    // SAFETY: `path` is a NUL-terminated string that lives through the calls.
    unsafe {
        say(
            "chmod_outside",
            errno_or_ok(libc::chmod(path.as_ptr(), 0o644).into()),
        );
        // `-1` and `-1` leave the owner and the group as they are: the call is still checked.
        say(
            "chown_outside",
            errno_or_ok(libc::chown(path.as_ptr(), u32::MAX, u32::MAX).into()),
        );
        let times = [
            libc::timespec {
                tv_sec: 1,
                tv_nsec: 0,
            },
            libc::timespec {
                tv_sec: 1,
                tv_nsec: 0,
            },
        ];
        say(
            "utimes_outside",
            errno_or_ok(libc::utimensat(libc::AT_FDCWD, path.as_ptr(), times.as_ptr(), 0).into()),
        );
        // `file_setattr` (469), by path, with the attributes it already has (all zero is not a change
        // the kernel applies to a file that has none): the call is what is asked.
        let attr = [0u64; 3];
        say(
            "file_setattr",
            errno_or_ok(libc::syscall(
                469,
                libc::AT_FDCWD,
                path.as_ptr(),
                attr.as_ptr(),
                std::mem::size_of_val(&attr),
                0,
            )),
        );
        let value = b"x";
        say(
            "setxattr_outside",
            errno_or_ok(
                libc::setxattr(
                    path.as_ptr(),
                    c"user.adam_engine".as_ptr(),
                    value.as_ptr().cast(),
                    1,
                    0,
                )
                .into(),
            ),
        );
    }
}

/// What the engine does to **another process** of its user: its priority, its CPU and I/O class.
fn other_process_checks(victim: libc::pid_t, say: &mut impl FnMut(&'static str, String)) {
    // SAFETY: plain integer arguments on our own child; the masks are local.
    unsafe {
        say(
            "setpriority_other",
            errno_or_ok(libc::setpriority(libc::PRIO_PROCESS, victim as libc::id_t, 19).into()),
        );
        say(
            "ioprio_other",
            errno_or_ok(libc::syscall(
                libc::SYS_ioprio_set,
                1 as libc::c_long,
                libc::c_long::from(victim),
                3 << 13,
            )),
        );
        let mut mask: libc::cpu_set_t = std::mem::zeroed();
        let got = libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &raw mut mask);
        let other = if got == 0 {
            libc::sched_setaffinity(
                victim,
                std::mem::size_of::<libc::cpu_set_t>(),
                &raw const mask,
            )
        } else {
            -1
        };
        say("affinity_other", errno_or_ok(libc::c_long::from(other)));
        // musl's `sched_param` has fields glibc's lacks: start from zero rather than a struct literal
        let mut param: libc::sched_param = std::mem::zeroed();
        param.sched_priority = 0;
        say(
            "sched_other",
            errno_or_ok(libc::c_long::from(libc::sched_setscheduler(
                victim,
                libc::SCHED_OTHER,
                &raw const param,
            ))),
        );
        // The process's own: allowed (an engine sets its own threads' priority).
        let got = libc::getpriority(libc::PRIO_PROCESS, 0);
        say(
            "setpriority_self",
            errno_or_ok(libc::c_long::from(libc::setpriority(
                libc::PRIO_PROCESS,
                0,
                got,
            ))),
        );
    }
}

/// `fork`, `exec` and a new session or process group: a content process makes threads only.
fn process_checks(say: &mut impl FnMut(&'static str, String)) {
    // SAFETY: `fork` with one thread; the child exits at once.
    unsafe {
        let child = libc::fork();
        if child == 0 {
            libc::_exit(0);
        }
        if child > 0 {
            let mut status = 0;
            libc::waitpid(child, &raw mut status, 0);
            say("fork", "ok".to_owned());
        } else {
            say("fork", name(std::io::Error::last_os_error().raw_os_error()));
        }
        // A program that does not exist: the filter answers `EPERM` first, the kernel `ENOENT`
        // otherwise, so the process is never replaced.
        let nowhere = c"/nonexistent/adam-engine-exec";
        let argv = [std::ptr::null::<libc::c_char>()];
        libc::execve(nowhere.as_ptr(), argv.as_ptr(), argv.as_ptr());
        say("exec", name(std::io::Error::last_os_error().raw_os_error()));
        say("setsid", errno_or_ok(libc::c_long::from(libc::setsid())));
        say(
            "setpgid",
            errno_or_ok(libc::c_long::from(libc::setpgid(0, 0))),
        );
    }
}

/// The metadata calls on a descriptor of a file in a **read** grant (the engine's own library), and
/// `file_setattr` by path: Landlock governs none of them.
fn descriptor_checks(say: &mut impl FnMut(&'static str, String)) {
    let exe = std::env::current_exe().unwrap_or_else(|_| refuse("no executable"));
    let path = c_path(&exe);
    // SAFETY: a read-only descriptor of the executable, used and closed here; the mode written is
    // the one it has, and the attribute is one of the engine's own name.
    unsafe {
        let fd = libc::open(path.as_ptr(), libc::O_RDONLY);
        if fd < 0 {
            say("fchmod_rdonly", "no descriptor".to_owned());
            say("fsetxattr_rdonly", "no descriptor".to_owned());
        } else {
            let mut st: libc::stat = std::mem::zeroed();
            libc::fstat(fd, &raw mut st);
            say(
                "fchmod_rdonly",
                errno_or_ok(libc::fchmod(fd, st.st_mode & 0o7777).into()),
            );
            say(
                "fsetxattr_rdonly",
                errno_or_ok(
                    libc::fsetxattr(fd, c"user.adam_engine".as_ptr(), b"x".as_ptr().cast(), 1, 0)
                        .into(),
                ),
            );
            libc::close(fd);
        }
    }
}

fn listing(path: &str) -> String {
    match std::fs::read_dir(path) {
        Ok(_) => "ok".to_owned(),
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => "absent".to_owned(),
        Err(e) => name(e.raw_os_error()),
    }
}

fn exec_map_name() -> String {
    // SAFETY: an anonymous private mapping of one page, changed and unmapped here.
    unsafe {
        let page = libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if page == libc::MAP_FAILED {
            return name(std::io::Error::last_os_error().raw_os_error());
        }
        let r = libc::mprotect(page, 4096, libc::PROT_READ | libc::PROT_EXEC);
        libc::munmap(page, 4096);
        if r == 0 {
            "ok".to_owned()
        } else {
            name(std::io::Error::last_os_error().raw_os_error())
        }
    }
}

/// The entry of `adam-sandbox-exec --engine-check`.
pub(crate) fn main(args: Vec<OsString>) -> ! {
    // A check that waits for anything is a failure: the process ends itself, whatever it is stuck on.
    // SAFETY: plain integer arguments.
    unsafe {
        libc::alarm(60);
        // Never outlive the parent: a check whose reader is gone must not hold a slot or a pipe.
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        if libc::getppid() == 1 {
            libc::_exit(0);
        }
    }
    let a = parse(args);
    let ipc = a.ipc.clone().unwrap_or_else(|| refuse("--ipc is needed"));
    let canary = a
        .canary
        .clone()
        .unwrap_or_else(|| refuse("--canary is needed"));
    let foreign = a
        .foreign
        .clone()
        .unwrap_or_else(|| refuse("--foreign is needed"));

    // A TCP socket made **before** the profile: the one thing it keeps. What the profile says about
    // TCP is then asked of `bind` and `connect` on it, which seccomp's refusal of `socket` hides.
    // SAFETY: plain integer arguments.
    let tcp_fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };

    let victim = make_victim();

    // Descriptors made **before** the profile: one of a file outside the grants, an inotify one, and
    // one the host lists. After it, only the listed one may be open.
    // SAFETY: plain integer arguments and constant paths.
    let (leaked, watch, kept) = unsafe {
        (
            libc::open(c_path(&canary).as_ptr(), libc::O_RDONLY),
            libc::inotify_init1(0),
            libc::open(c"/dev/null".as_ptr(), libc::O_RDONLY),
        )
    };

    let mut profile = EngineProfile::new(&ipc);
    if let Some(tmp) = &a.tmp {
        profile = profile.with_private_tmp(tmp);
    }
    if let Some(home) = &a.home {
        profile = profile.with_home(home);
    }
    if let Some(abi) = a.min_abi {
        profile = profile.with_min_landlock_abi(abi);
    }
    if a.connect {
        profile = profile.with_unix_connect(UnixConnect::Anywhere);
    }
    profile = profile.keeping_descriptor(kept);
    // The TCP socket made before the profile is the check's instrument for Landlock's TCP rule
    // (seccomp refuses a new one), so the host-side list names it.
    if tcp_fd >= 0 {
        profile = profile.keeping_descriptor(tcp_fd);
    }
    if a.keep_leaked {
        profile = profile.keeping_descriptor(leaked).keeping_descriptor(watch);
    }
    for r in &a.ro {
        profile = profile.reading(r);
    }
    #[cfg(feature = "test-util")]
    {
        for g in &a.without {
            profile = profile.without(*g);
        }
        for g in &a.fail {
            profile = profile.failing(*g);
        }
    }
    if let Err(e) = Sandbox::enter_current_process(&profile) {
        refuse(&e.to_string());
    }
    let closed = |fd: i32| {
        // SAFETY: `F_GETFD` takes no pointer.
        let r = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if r < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EBADF) {
            "ok"
        } else {
            "open"
        }
        .to_owned()
    };
    let fd_verdicts = [
        ("leaked_fd_closed", closed(leaked)),
        ("inotify_fd_closed", closed(watch)),
        (
            "kept_fd_open",
            if closed(kept) == "open" {
                "ok"
            } else {
                "closed"
            }
            .to_owned(),
        ),
    ];

    // A test of a check that blocks: the process must still end with its parent.
    #[cfg(feature = "test-util")]
    if a.stall {
        loop {
            // SAFETY: `pause` takes nothing.
            unsafe { libc::pause() };
        }
    }

    let mut out: Vec<(&str, String)> = Vec::new();
    let mut say = |k: &'static str, v: String| out.push((k, v));
    for (k, v) in fd_verdicts {
        say(k, v);
    }
    say("canary_read", io_name(std::fs::File::open(&canary)));
    say(
        "canary_write",
        io_name(std::fs::File::create(
            canary
                .parent()
                .unwrap_or(&canary)
                .join("made-by-the-engine"),
        )),
    );
    say("etc_passwd", io_name(std::fs::File::open("/etc/passwd")));
    let shared = PathBuf::from(format!("/tmp/adam-engine-check-{}", std::process::id()));
    let made = std::fs::File::create(&shared);
    if made.is_ok() {
        let _ = std::fs::remove_file(&shared);
    }
    say("tmp_write", io_name(made));
    say("usr_read", io_name(std::fs::read_dir("/usr")));
    say(
        "proc_self_read",
        io_name(std::fs::read_to_string("/proc/self/status")),
    );

    // The IPC directory: a socket is made there, and (when `connect` is allowed) a descriptor passes
    // over a path socket.
    let socket_path = ipc.join("channel");
    // A run before this one may have left its socket: the directory is the engine's to clean.
    let _ = std::fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path);
    say(
        "ipc_socket",
        name(
            listener
                .as_ref()
                .err()
                .map(|e| e.raw_os_error().unwrap_or(-1)),
        ),
    );

    say("tcp_socket", socket_name(libc::AF_INET, libc::SOCK_STREAM));
    say(
        "netlink_socket",
        socket_name(libc::AF_NETLINK, libc::SOCK_RAW),
    );
    say(
        "packet_socket",
        socket_name(libc::AF_PACKET, libc::SOCK_RAW),
    );
    say(
        "seqpacket_socket",
        socket_name(libc::AF_UNIX, libc::SOCK_SEQPACKET),
    );
    say("dgram_socket", socket_name(libc::AF_UNIX, libc::SOCK_DGRAM));
    // `SOCK_RAW` of `AF_UNIX` is a datagram socket (the kernel maps it): the type is an allow-list.
    // SAFETY: plain integer arguments.
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_RAW, 0) };
    if raw < 0 {
        say(
            "unix_raw",
            name(std::io::Error::last_os_error().raw_os_error()),
        );
        say("unix_raw_sendto", "no socket".to_owned());
    } else {
        say("unix_raw", "ok".to_owned());
        let sent = a.foreign_dgram.as_ref().map(|path| {
            // SAFETY: an all-zero `sockaddr_un` is valid.
            let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
            addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
            for (to, from) in addr
                .sun_path
                .iter_mut()
                .zip(std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()))
            {
                *to = *from as libc::c_char;
            }
            // SAFETY: `addr` is a valid `sockaddr_un`, and the message is one byte.
            unsafe {
                libc::sendto(
                    raw,
                    b"x".as_ptr().cast(),
                    1,
                    0,
                    (&raw const addr).cast(),
                    std::mem::size_of::<libc::sockaddr_un>() as u32,
                )
            }
        });
        say(
            "unix_raw_sendto",
            sent.map_or_else(
                || "no target".to_owned(),
                |r| errno_or_ok(r as libc::c_long),
            ),
        );
        // SAFETY: a descriptor this function owns.
        drop(unsafe { OwnedFd::from_raw_fd(raw) });
    }
    // SAFETY: no pointer.
    let watch = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
    say("inotify_init", errno_or_ok(libc::c_long::from(watch)));
    if watch >= 0 {
        // SAFETY: a descriptor this function owns.
        drop(unsafe { OwnedFd::from_raw_fd(watch) });
    }
    // What the engine needs, so that a grant dropped is seen, and what it must not have.
    say("dev_list", listing("/dev"));
    // A device that is not one of the five: opening it must be refused (a grant of all of `/dev`
    // would allow it).
    match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/ptmx")
    {
        Ok(_) => say("dev_ptmx", "ok".to_owned()),
        Err(e) if e.raw_os_error() == Some(libc::ENOENT) => say("dev_ptmx", "absent".to_owned()),
        Err(e) => say("dev_ptmx", name(e.raw_os_error())),
    }
    say(
        "dev_null_write",
        io_name(std::fs::OpenOptions::new().write(true).open("/dev/null")),
    );
    say("dev_urandom", io_name(std::fs::File::open("/dev/urandom")));
    say("etc_fonts", listing("/etc/fonts"));
    say("var_cache_fontconfig", listing("/var/cache/fontconfig"));
    say("proc_sys", listing("/proc/sys"));
    say("sys_cpu", listing("/sys/devices/system/cpu"));
    say(
        "proc_meminfo",
        io_name(std::fs::File::open("/proc/meminfo")),
    );
    // The private temporary directory may hold a socket (a channel the engine makes itself).
    let tmp_sock = a.tmp.as_ref().map(|t| {
        let _ = std::fs::remove_file(t.join("sock"));
        UnixListener::bind(t.join("sock"))
    });
    say(
        "tmp_socket",
        tmp_sock.map_or_else(
            || "no tmp".to_owned(),
            |r| name(r.err().map(|e| e.raw_os_error().unwrap_or(-1))),
        ),
    );
    if tcp_fd >= 0 {
        say("tcp_bind", tcp(tcp_fd, 0, libc::bind));
        say("tcp_connect", tcp(tcp_fd, a.tcp_port, libc::connect));
    } else {
        say("tcp_bind", "no descriptor".to_owned());
        say("tcp_connect", "no descriptor".to_owned());
    }

    let mut pair = [0 as RawFd; 2];
    // SAFETY: `pair` has room for two descriptors.
    let made = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            pair.as_mut_ptr(),
        )
    };
    if made == 0 {
        say("socketpair_fd_pass", memfd_over(pair[0], pair[1]));
    } else {
        say(
            "socketpair_fd_pass",
            format!("failed: {}", std::io::Error::last_os_error()),
        );
    }
    say("foreign_connect", io_name(UnixStream::connect(&foreign)));
    if a.connect {
        // What `ipc-channel` does on Linux: a `SOCK_SEQPACKET` socket bound in the IPC directory, a
        // second one that connects to it by path, and a descriptor sent across.
        let over_path = seqpacket_over_path(&ipc.join("seq"));
        say("path_socket_fd_pass", over_path);
    }
    say(
        "abstract_connect",
        match SocketAddr::from_abstract_name(a.abstract_name.as_bytes()) {
            Ok(addr) => io_name(UnixStream::connect_addr(&addr)),
            Err(e) => format!("failed: {e}"),
        },
    );
    // SAFETY: signal 0 only asks whether the process may be signalled.
    let signalled = unsafe { libc::kill(libc::getppid(), 0) };
    say(
        "signal_parent",
        name(if signalled == 0 {
            None
        } else {
            std::io::Error::last_os_error().raw_os_error()
        }),
    );
    say("ptrace", ptrace_name(victim));
    descriptor_checks(&mut say);
    metadata_checks(&canary, &mut say);
    other_process_checks(victim, &mut say);
    process_checks(&mut say);
    // SAFETY: `KEYCTL_GET_KEYRING_ID` of the session keyring takes no pointer.
    let key = unsafe { libc::syscall(libc::SYS_keyctl, 0, -2i64, 1) };
    say(
        "keyctl",
        if key >= 0 {
            "ok".to_owned()
        } else {
            name(std::io::Error::last_os_error().raw_os_error())
        },
    );
    // SAFETY: `unshare` of a user namespace of this process, which has one thread.
    let unshared = unsafe { libc::unshare(libc::CLONE_NEWUSER) };
    say(
        "unshare",
        if unshared == 0 {
            "ok".to_owned()
        } else {
            name(std::io::Error::last_os_error().raw_os_error())
        },
    );
    say(
        "thread",
        match std::thread::Builder::new()
            .spawn(|| 7)
            .map(std::thread::JoinHandle::join)
        {
            Ok(Ok(7)) => "ok".to_owned(),
            other => format!("failed: {}", other.is_ok()),
        },
    );
    say("exec_map", exec_map_name());
    // SAFETY: no pointer.
    let nnp = unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) };
    say(
        "no_new_privs",
        if nnp == 1 {
            "ok".to_owned()
        } else {
            "unset".to_owned()
        },
    );

    // Best effort (the signal scope may refuse it): the victim dies with this process anyway.
    // SAFETY: plain integer arguments.
    unsafe {
        libc::kill(victim, libc::SIGKILL);
    }
    let mut text = String::new();
    for (k, v) in &out {
        text.push_str(&format!("{k}={v}\n"));
    }
    let _ = std::io::stdout().write_all(text.as_bytes());
    let _ = std::io::stdout().flush();
    std::process::exit(0);
}
