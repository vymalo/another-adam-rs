//! What runs **inside** a sandboxed command's process before the command: Landlock, a seccomp
//! filter, `no_new_privs`, every descriptor above 2 closed, and `exec`.
//!
//! It is a program of its own (`adam-sandbox-exec`) on purpose: it runs after `exec`, single
//! threaded, so it may allocate and lock freely, and nothing between `fork` and `exec` in the host
//! process (the only place where that is not allowed) does more than a `Command` already does. The
//! host builds the arguments; this reads them and refuses to run the command when **any** step fails
//! (exit 125, nothing executed): it never runs the command with fewer guards than it was asked for.
//!
//! ```text
//! adam-sandbox-exec --probe
//! adam-sandbox-exec --engine-check ...      (the canary of the engine profile: see `engine_check`)
//! adam-sandbox-exec [--net] [--no-regroup] [--no-ipc] [--no-landlock] [--no-seccomp]
//!                   [--ro PATH]... [--rw PATH]... [--dev PATH]... [--check CANARY] -- [PROGRAM [ARG]...]
//! ```
//!
//! A `--no-*` switch is passed when the host found that layer missing on this machine (the sandbox
//! then says `Partial`), and by a test to show that a guard is what stops an escape. With `--check`
//! the helper does not run a program: after applying everything it checks that the canary file cannot
//! be opened, that a unix socket cannot be made, and that `no_new_privs` is set, and exits 0 or 1.
//!
//! All `unsafe` of the sandbox is in this file (raw system calls), and the seccomp program is built
//! by the safe [`crate::seccomp`] module.

#![allow(unsafe_code)]

use std::ffi::{CString, OsString};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
use crate::seccomp::{self, Options};

/// Exit status of the helper when it could not make the sandbox: the command did not run.
pub const EXIT_REFUSED: i32 = 125;

// Landlock, `include/uapi/linux/landlock.h`.
const FS_EXECUTE: u64 = 1 << 0;
const FS_WRITE_FILE: u64 = 1 << 1;
const FS_READ_FILE: u64 = 1 << 2;
const FS_READ_DIR: u64 = 1 << 3;
const FS_REMOVE_DIR: u64 = 1 << 4;
const FS_REMOVE_FILE: u64 = 1 << 5;
const FS_MAKE_CHAR: u64 = 1 << 6;
const FS_MAKE_DIR: u64 = 1 << 7;
const FS_MAKE_REG: u64 = 1 << 8;
const FS_MAKE_SOCK: u64 = 1 << 9;
const FS_MAKE_FIFO: u64 = 1 << 10;
const FS_MAKE_BLOCK: u64 = 1 << 11;
const FS_MAKE_SYM: u64 = 1 << 12;
const FS_REFER: u64 = 1 << 13;
const FS_TRUNCATE: u64 = 1 << 14;
const FS_IOCTL_DEV: u64 = 1 << 15;
const NET_BIND_TCP: u64 = 1 << 0;
const NET_CONNECT_TCP: u64 = 1 << 1;
const SCOPE_ABSTRACT_UNIX_SOCKET: u64 = 1 << 0;
const SCOPE_SIGNAL: u64 = 1 << 1;
const RULE_PATH_BENEATH: libc::c_long = 1;
const CREATE_RULESET_VERSION: libc::c_long = 1;

/// What the files of a directory tree may be asked.
const READ: u64 = FS_EXECUTE | FS_READ_FILE | FS_READ_DIR;
const WRITE: u64 = READ
    | FS_WRITE_FILE
    | FS_REMOVE_DIR
    | FS_REMOVE_FILE
    | FS_MAKE_DIR
    | FS_MAKE_REG
    | FS_MAKE_FIFO
    | FS_MAKE_SYM
    | FS_REFER
    | FS_TRUNCATE;
/// What a device file (`/dev/null`) may be asked: not execute, not a listing.
const DEVICE: u64 = FS_READ_FILE | FS_WRITE_FILE | FS_TRUNCATE | FS_IOCTL_DEV;
/// The rights that mean something for a file that is not a directory.
const FILE_ONLY: u64 = FS_EXECUTE | FS_WRITE_FILE | FS_READ_FILE | FS_TRUNCATE | FS_IOCTL_DEV;

#[repr(C)]
struct RulesetAttr {
    handled_access_fs: u64,
    handled_access_net: u64,
    scoped: u64,
}

#[repr(C, packed)]
struct PathBeneath {
    allowed_access: u64,
    parent_fd: i32,
}

/// The Landlock ABI of this kernel: 0 when there is none (not built in, or not in the boot's LSM
/// list).
#[must_use]
pub fn landlock_abi() -> u32 {
    // SAFETY: a documented query: no attribute, size 0, the version flag.
    let v = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            std::ptr::null::<RulesetAttr>(),
            0usize,
            CREATE_RULESET_VERSION,
        )
    };
    u32::try_from(v).unwrap_or(0)
}

/// Whether the kernel takes a seccomp filter (and a program may install one).
#[must_use]
pub fn seccomp_available() -> bool {
    // The filter is written for these two architectures only.
    // SAFETY: `PR_GET_SECCOMP` takes no pointer.
    cfg!(any(target_arch = "x86_64", target_arch = "aarch64"))
        && unsafe { libc::prctl(libc::PR_GET_SECCOMP) >= 0 }
}

fn refuse(why: &str) -> ! {
    eprintln!("adam-sandbox-exec: refusing to run the command: {why}");
    std::process::exit(EXIT_REFUSED);
}

#[derive(Default)]
struct Args {
    net: bool,
    no_regroup: bool,
    no_ipc: bool,
    no_landlock: bool,
    pretend_no_landlock: bool,
    no_seccomp: bool,
    ro: Vec<PathBuf>,
    rw: Vec<PathBuf>,
    dev: Vec<PathBuf>,
    check: Option<PathBuf>,
    program: Vec<OsString>,
}

fn parse(mut it: impl Iterator<Item = OsString>) -> Args {
    let mut a = Args::default();
    while let Some(arg) = it.next() {
        match arg.to_str() {
            Some("--net") => a.net = true,
            Some("--no-regroup") => a.no_regroup = true,
            Some("--no-ipc") => a.no_ipc = true,
            Some("--no-landlock") => a.no_landlock = true,
            Some("--pretend-no-landlock") => a.pretend_no_landlock = true,
            Some("--no-seccomp") => a.no_seccomp = true,
            Some(flag @ ("--ro" | "--rw" | "--dev")) => {
                let Some(path) = it.next() else {
                    refuse(&format!("{flag} needs a path"));
                };
                match flag {
                    "--ro" => a.ro.push(path.into()),
                    "--rw" => a.rw.push(path.into()),
                    _ => a.dev.push(path.into()),
                }
            }
            Some("--check") => {
                let Some(path) = it.next() else {
                    refuse("--check needs a path");
                };
                a.check = Some(path.into());
            }
            Some("--") => {
                a.program = it.collect();
                return a;
            }
            _ => refuse(&format!("unknown argument {arg:?}")),
        }
    }
    refuse("no `--` and no command");
}

/// The entry of `adam-sandbox-exec`.
pub fn main() -> ! {
    let mut it = std::env::args_os();
    it.next();
    let mut peek: Vec<OsString> = it.collect();
    if peek.first().is_some_and(|a| a == "--probe") {
        println!(
            "landlock={} seccomp={}",
            landlock_abi(),
            u8::from(seccomp_available())
        );
        std::process::exit(0);
    }
    if peek.first().is_some_and(|a| a == "--engine-check") {
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        crate::engine_check::main(peek.split_off(1));
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        refuse("there is no engine profile for this architecture");
    }
    let args = parse(peek.drain(..));
    if args.program.is_empty() && args.check.is_none() {
        refuse("there is no command");
    }
    // Nothing may gain privileges from here: setuid programs and file capabilities stop working,
    // which is what stops `sudo`. Required by seccomp and Landlock for an unprivileged process.
    if let Err(e) = set_no_new_privs() {
        refuse(&e);
    }
    if !args.no_landlock {
        landlock(&args);
    }
    if !args.no_seccomp {
        install_filter(&args);
    }
    // Every descriptor above stderr goes: what the host (or its parent) left open is not the
    // command's. After the ruleset is applied, so its own descriptor goes too.
    // SAFETY: plain integer arguments.
    let closed = unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) };
    if closed != 0 {
        refuse("cannot close the inherited descriptors");
    }
    if let Some(canary) = &args.check {
        check(canary, &args);
    }
    exec(&args.program);
}

/// What `--check` verifies, after everything is applied.
fn check(canary: &std::path::Path, args: &Args) -> ! {
    let mut failures: Vec<String> = Vec::new();
    if std::fs::File::open(canary).is_ok() {
        failures.push(format!("{} can be read", canary.display()));
    }
    // SAFETY: plain integer arguments.
    let unix = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if unix >= 0 && !args.no_seccomp {
        failures.push("a unix socket can be made".to_owned());
    }
    // SAFETY: plain integer arguments.
    let tcp = unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) };
    if tcp >= 0 && !args.net && !args.no_seccomp {
        failures.push("a TCP socket can be made with the network off".to_owned());
    }
    // SAFETY: no pointer.
    if unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) } != 1 {
        failures.push("no_new_privs is not set".to_owned());
    }
    if failures.is_empty() {
        std::process::exit(0);
    }
    eprintln!("adam-sandbox-exec: {}", failures.join("; "));
    std::process::exit(1);
}

fn exec(program: &[OsString]) -> ! {
    let argv: Vec<CString> = program
        .iter()
        .map(|a| CString::new(a.as_bytes()).unwrap_or_else(|_| refuse("a NUL in an argument")))
        .collect();
    let mut ptrs: Vec<*const libc::c_char> = argv.iter().map(|a| a.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    // SAFETY: `ptrs` is a NULL-terminated array of pointers to NUL-terminated strings that live
    // until `execvp` replaces the process.
    unsafe { libc::execvp(ptrs[0], ptrs.as_ptr()) };
    let e = std::io::Error::last_os_error();
    eprintln!("adam-sandbox-exec: cannot run {:?}: {e}", program[0]);
    std::process::exit(127);
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
fn install_filter(_args: &Args) {
    refuse("there is no seccomp filter for this architecture");
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn install_filter(args: &Args) {
    let program = match seccomp::build(&Options {
        network: args.net,
        regroup: !args.no_regroup,
        sysv_ipc: !args.no_ipc,
    }) {
        Ok(p) => p,
        Err(e) => refuse(&e),
    };
    if let Err(e) = install_program(&program) {
        refuse(&e);
    }
}

/// Install `program` as the seccomp filter of this thread and the threads it makes after. The caller
/// has set `no_new_privs`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) fn install_program(program: &[libc::sock_filter]) -> Result<(), String> {
    let fprog = libc::sock_fprog {
        len: u16::try_from(program.len()).map_err(|_| "the filter is too long".to_owned())?,
        filter: program.as_ptr().cast_mut().cast(),
    };
    // SAFETY: `fprog` points to `program`, which outlives the call; the kernel copies it.
    let r = unsafe {
        libc::syscall(
            libc::SYS_seccomp,
            1u32, // SECCOMP_SET_MODE_FILTER
            0u32,
            &raw const fprog,
        )
    };
    if r != 0 {
        return Err(format!(
            "cannot install the seccomp filter: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(())
}

/// Whether `path` is on a filesystem mounted read-only (`ST_RDONLY`): nobody can write it, whoever
/// owns it and whatever its mode (an AppImage's squashfs, a read-only bind mount).
pub(crate) fn read_only_fs(path: &std::path::Path) -> bool {
    let Ok(c) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` is a NUL-terminated path, and `st` is a buffer the call fills.
    unsafe {
        let mut st: libc::statvfs = std::mem::zeroed();
        libc::statvfs(c.as_ptr(), &raw mut st) == 0 && st.f_flag & libc::ST_RDONLY != 0
    }
}

/// Close every descriptor above standard error except `keep`: what was made before keeps no power.
pub(crate) fn close_descriptors_except(keep: &[i32]) -> Result<(), String> {
    let mut keep: Vec<u32> = keep
        .iter()
        .filter_map(|fd| u32::try_from(*fd).ok())
        .filter(|fd| *fd > 2)
        .collect();
    keep.sort_unstable();
    keep.dedup();
    let mut from = 3u32;
    for fd in keep.into_iter().chain([u32::MAX]) {
        if fd > from {
            // SAFETY: plain integer arguments.
            let r = unsafe { libc::syscall(libc::SYS_close_range, from, fd - 1, 0u32) };
            if r != 0 {
                return Err(format!(
                    "cannot close the inherited descriptors: {}",
                    std::io::Error::last_os_error()
                ));
            }
        }
        from = fd.saturating_add(1);
    }
    Ok(())
}

/// Set `no_new_privs`: setuid programs and file capabilities stop working, and an unprivileged
/// process may install a seccomp filter and a Landlock ruleset.
pub(crate) fn set_no_new_privs() -> Result<(), String> {
    // SAFETY: no pointer.
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err("cannot set no_new_privs".to_owned());
    }
    Ok(())
}

fn landlock(args: &Args) {
    let spec = LandlockSpec {
        pretend_none: args.pretend_no_landlock,
        allow_tcp: args.net,
        min_abi: 1,
        ro: &args.ro,
        rw: &args.rw,
        rw_sockets: &[],
        dev: &args.dev,
        strict_rw: false,
    };
    if let Err(e) = apply_landlock(&spec) {
        refuse(&e);
    }
}

/// What a Landlock ruleset is made of.
pub(crate) struct LandlockSpec<'a> {
    /// A test of a kernel without Landlock: behave as if there were none.
    pub(crate) pretend_none: bool,
    /// TCP stays open (the network is on). Off: bind and connect are handled and never granted.
    pub(crate) allow_tcp: bool,
    /// The lowest Landlock ABI that is acceptable: a lower one is a refusal, never a partial ruleset.
    pub(crate) min_abi: u32,
    pub(crate) ro: &'a [PathBuf],
    pub(crate) rw: &'a [PathBuf],
    /// Read and write, and the right to make a unix socket file (a directory an IPC channel binds in).
    pub(crate) rw_sockets: &'a [PathBuf],
    pub(crate) dev: &'a [PathBuf],
    /// A writable path that cannot be opened is a refusal (a read-only one that is not there is
    /// skipped: a toolchain the person has not installed).
    pub(crate) strict_rw: bool,
}

/// Restrict this thread, and every thread it makes after, to `spec`. Returns the ABI that was used.
pub(crate) fn apply_landlock(spec: &LandlockSpec<'_>) -> Result<u32, String> {
    let abi = if spec.pretend_none { 0 } else { landlock_abi() };
    if abi == 0 {
        return Err("Landlock is not available in this kernel".to_owned());
    }
    if abi < spec.min_abi {
        return Err(format!(
            "Landlock ABI {abi} is older than the ABI {} this needs",
            spec.min_abi
        ));
    }
    let mut fs = FS_EXECUTE
        | FS_WRITE_FILE
        | FS_READ_FILE
        | FS_READ_DIR
        | FS_REMOVE_DIR
        | FS_REMOVE_FILE
        | FS_MAKE_CHAR
        | FS_MAKE_DIR
        | FS_MAKE_REG
        | FS_MAKE_SOCK
        | FS_MAKE_FIFO
        | FS_MAKE_BLOCK
        | FS_MAKE_SYM;
    if abi >= 2 {
        fs |= FS_REFER;
    }
    if abi >= 3 {
        fs |= FS_TRUNCATE;
    }
    if abi >= 5 {
        fs |= FS_IOCTL_DEV;
    }
    // Every right the kernel knows is handled (so denied unless a rule grants it); a TCP right is
    // handled and never granted when the network is off. The scopes keep the command from
    // connecting to an abstract unix socket and from signalling a process outside its domain.
    let net = if abi >= 4 && !spec.allow_tcp {
        NET_BIND_TCP | NET_CONNECT_TCP
    } else {
        0
    };
    let scoped = if abi >= 6 {
        SCOPE_ABSTRACT_UNIX_SOCKET | SCOPE_SIGNAL
    } else {
        0
    };
    let attr = RulesetAttr {
        handled_access_fs: fs,
        handled_access_net: net,
        scoped,
    };
    // SAFETY: `attr` is a valid `landlock_ruleset_attr`; its size is passed.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const attr,
            std::mem::size_of::<RulesetAttr>(),
            0u32,
        )
    };
    let Ok(fd) = i32::try_from(fd) else {
        return Err("cannot create the Landlock ruleset".to_owned());
    };
    if fd < 0 {
        return Err(format!(
            "cannot create the Landlock ruleset: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: `fd` is a fresh descriptor this function owns.
    let ruleset = unsafe { OwnedFd::from_raw_fd(fd) };
    for (paths, rights, writable) in [
        (spec.ro, READ, false),
        (spec.rw, WRITE, true),
        (spec.rw_sockets, WRITE | FS_MAKE_SOCK, true),
        (spec.dev, DEVICE, false),
    ] {
        for path in paths {
            let opened = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_PATH | libc::O_CLOEXEC)
                .open(path);
            let file = match opened {
                Ok(f) => f,
                // A path that is not there is nothing to grant (a toolchain the person has not
                // installed): not a failure, and not a grant either.
                Err(_) if !(writable && spec.strict_rw) => continue,
                Err(e) => {
                    return Err(format!("cannot open {} to grant it: {e}", path.display()));
                }
            };
            let is_dir = file.metadata().is_ok_and(|m| m.is_dir());
            let mut allowed = rights & fs;
            if !is_dir {
                allowed &= FILE_ONLY;
            }
            let rule = PathBeneath {
                allowed_access: allowed,
                parent_fd: file.as_raw_fd(),
            };
            // SAFETY: `rule` is a valid `landlock_path_beneath_attr` and `ruleset` a ruleset.
            let r = unsafe {
                libc::syscall(
                    libc::SYS_landlock_add_rule,
                    ruleset.as_raw_fd(),
                    RULE_PATH_BENEATH,
                    &raw const rule,
                    0u32,
                )
            };
            if r != 0 {
                return Err(format!(
                    "cannot add the Landlock rule for {}: {}",
                    path.display(),
                    std::io::Error::last_os_error()
                ));
            }
        }
    }
    // SAFETY: a ruleset descriptor and no flags.
    let r = unsafe { libc::syscall(libc::SYS_landlock_restrict_self, ruleset.as_raw_fd(), 0u32) };
    if r != 0 {
        return Err(format!(
            "cannot apply the Landlock ruleset: {}",
            std::io::Error::last_os_error()
        ));
    }
    Ok(abi)
}
