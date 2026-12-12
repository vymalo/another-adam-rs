//! The seccomp program of a sandboxed command, built as plain data (no `unsafe` here).
//!
//! It is an **allow-by-default** filter with a deny list, because a command is a shell that runs
//! anything the person's toolchain does: what is denied is what reaches outside the sandbox, and
//! each entry says what it closes.
//!
//! | Denied | Closes |
//! |---|---|
//! | every architecture but the native one, and on x86-64 the x32 numbers | the other-ABI bypass (`int 0x80`, x32): without it every rule below is void |
//! | `socket` of any domain but `AF_INET`/`AF_INET6` (and `AF_NETLINK` route), and of those when the network is off | D-Bus, `systemd-run --user`, Docker and Podman, ssh-agent, gpg-agent, the keyring, X11 and Wayland, abstract sockets, `AF_VSOCK`, `AF_PACKET` |
//! | `ptrace`, `process_vm_readv/writev`, `pidfd_getfd`, `kcmp` | reading and writing another process, taking its descriptors |
//! | `keyctl`, `add_key`, `request_key` | the kernel keyrings (the session keyring is inherited) |
//! | `unshare`, `setns`, `clone3`, `clone` with a namespace flag, `mount` and the new mount API, `pivot_root`, `chroot` | making a namespace to get capabilities in |
//! | `bpf`, `perf_event_open`, `userfaultfd`, `io_uring_*` | kernel attack surface a build never needs (`io_uring` also opens sockets without `socket`) |
//! | `ioctl` `TIOCSTI`, `TIOCLINUX`, `TIOCCONS` | typing into a terminal |
//! | `prlimit64` of another pid | changing another process's limits |
//! | without a pid namespace: `setsid`, `setpgid` | leaving the process group the host kills as a whole |
//! | without an IPC namespace: SysV shared memory, semaphores, message queues, POSIX queues | another program's segment |
//!
//! `socketpair` stays allowed (Node's child pipes are unix socket pairs).

use libc::{c_long, sock_filter};

/// What the filter is built for.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// The command may open TCP and UDP sockets.
    pub network: bool,
    /// The command may change its process group and session (a pid namespace holds it instead).
    pub regroup: bool,
    /// The command may use SysV and POSIX IPC (an IPC namespace holds it instead).
    pub sysv_ipc: bool,
}

#[cfg(target_arch = "x86_64")]
const NATIVE_ARCH: u32 = 0xC000_003E;
#[cfg(target_arch = "aarch64")]
const NATIVE_ARCH: u32 = 0xC000_00B7;

const ALLOW: u32 = 0x7fff_0000;
const KILL_PROCESS: u32 = 0x8000_0000;
const EPERM: u32 = 0x0005_0000 | 1;
const ENOSYS: u32 = 0x0005_0000 | 38;

const LD_W_ABS: u16 = 0x20;
const JEQ_K: u16 = 0x15;
const JSET_K: u16 = 0x45;
const JGE_K: u16 = 0x35;
const RET_K: u16 = 0x06;
const JA_K: u16 = 0x05;
const AND_K: u16 = 0x54;

const OFF_NR: u32 = 0;
const OFF_ARCH: u32 = 4;
const fn off_arg(i: u32) -> u32 {
    16 + 8 * i
}

const AF_UNIX: u32 = 1;
const SOCK_TYPE_MASK: u32 = 0xf;
const SOCK_STREAM: u32 = 1;
const SOCK_SEQPACKET: u32 = 5;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 10;
const AF_NETLINK: u32 = 16;
const NETLINK_ROUTE: u32 = 0;

const TIOCSTI: u32 = 0x5412;
const TIOCLINUX: u32 = 0x541C;
const TIOCCONS: u32 = 0x541D;

/// `CLONE_NEWNS | CLONE_NEWCGROUP | CLONE_NEWUTS | CLONE_NEWIPC | CLONE_NEWUSER | CLONE_NEWPID |
/// CLONE_NEWNET`
const CLONE_NEW_ANY: u32 =
    0x0002_0000 | 0x0200_0000 | 0x0400_0000 | 0x0800_0000 | 0x1000_0000 | 0x2000_0000 | 0x4000_0000;

#[derive(Clone, Copy)]
struct Label(usize);

#[derive(Default)]
struct Asm {
    insns: Vec<sock_filter>,
    /// `(instruction, is the true branch, label)`
    fixes: Vec<(usize, bool, Label)>,
    labels: Vec<Option<usize>>,
    /// `(instruction, label)` of the trampolines (`JA`) that [`relax`](Self::relax) made.
    gotos: Vec<(usize, Label)>,
}

impl Asm {
    fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    fn bind(&mut self, l: Label) {
        self.labels[l.0] = Some(self.insns.len());
    }

    fn push(&mut self, code: u16, k: u32) {
        self.insns.push(sock_filter {
            code,
            jt: 0,
            jf: 0,
            k,
        });
    }

    fn load(&mut self, off: u32) {
        self.push(LD_W_ABS, off);
    }

    /// `acc &= mask`
    fn and(&mut self, mask: u32) {
        self.push(AND_K, mask);
    }

    fn jump(&mut self, code: u16, k: u32, jt: Label, jf: Label) {
        let at = self.insns.len();
        self.push(code, k);
        self.fixes.push((at, true, jt));
        self.fixes.push((at, false, jf));
    }

    /// Always go to `l` (a conditional jump whose two branches are the same).
    fn goto(&mut self, l: Label) {
        self.jump(JEQ_K, 0, l, l);
    }

    fn ret(&mut self, value: u32) {
        self.push(RET_K, value);
    }

    /// A conditional jump reaches 255 instructions at most. A target farther than that is reached
    /// through a trampoline, an unconditional `JA` (a 32-bit offset) put right after the jump: the
    /// jump goes to it, and it goes on. A program that fits is left as it is.
    fn relax(&mut self) -> Result<(), String> {
        loop {
            let mut far = None;
            for (i, (at, _, label)) in self.fixes.iter().enumerate() {
                let target = self.labels[label.0].ok_or("a label was never bound")?;
                if target.checked_sub(at + 1).ok_or("a jump goes backwards")? > 255 {
                    far = Some(i);
                    break;
                }
            }
            let Some(i) = far else { return Ok(()) };
            let (at, is_true, label) = self.fixes[i];
            let new = self.label();
            // The instruction after `at` and everything after it moves down by one.
            for (a, _, _) in &mut self.fixes {
                if *a > at {
                    *a += 1;
                }
            }
            for (a, _) in &mut self.gotos {
                if *a > at {
                    *a += 1;
                }
            }
            for l in self.labels.iter_mut().flatten() {
                if *l > at {
                    *l += 1;
                }
            }
            self.insns.insert(
                at + 1,
                sock_filter {
                    code: JA_K,
                    jt: 0,
                    jf: 0,
                    k: 0,
                },
            );
            self.labels[new.0] = Some(at + 1);
            self.fixes[i] = (at, is_true, new);
            self.gotos.push((at + 1, label));
        }
    }

    fn finish(mut self) -> Result<Vec<sock_filter>, String> {
        self.relax()?;
        for (at, label) in std::mem::take(&mut self.gotos) {
            let target = self.labels[label.0].ok_or("a label was never bound")?;
            let offset = target.checked_sub(at + 1).ok_or("a jump goes backwards")?;
            self.insns[at].k = u32::try_from(offset).map_err(|_| "a jump is too far".to_owned())?;
        }
        for (at, is_true, label) in std::mem::take(&mut self.fixes) {
            let target = self.labels[label.0].ok_or("a label was never bound")?;
            let offset = target.checked_sub(at + 1).ok_or("a jump goes backwards")?;
            let offset = u8::try_from(offset).map_err(|_| "a jump is too far".to_owned())?;
            if is_true {
                self.insns[at].jt = offset;
            } else {
                self.insns[at].jf = offset;
            }
        }
        Ok(self.insns)
    }
}

struct Exits {
    allow: Label,
    kill: Label,
    eperm: Label,
    enosys: Label,
}

fn nr(n: c_long) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `if syscall == n { return action }`
fn deny(a: &mut Asm, n: c_long, to: Label) {
    let next = a.label();
    a.load(OFF_NR);
    a.jump(JEQ_K, nr(n), to, next);
    a.bind(next);
}

/// `if syscall == n && arg(i) == value { return action }`
fn deny_arg_eq(a: &mut Asm, n: c_long, i: u32, value: u32, to: Label) {
    let (hit, next) = (a.label(), a.label());
    a.load(OFF_NR);
    a.jump(JEQ_K, nr(n), hit, next);
    a.bind(hit);
    a.load(off_arg(i));
    a.jump(JEQ_K, value, to, next);
    a.bind(next);
}

/// `if syscall == n && arg(i) & mask != 0 { return action }`
fn deny_arg_mask(a: &mut Asm, n: c_long, i: u32, mask: u32, to: Label) {
    let (hit, next) = (a.label(), a.label());
    a.load(OFF_NR);
    a.jump(JEQ_K, nr(n), hit, next);
    a.bind(hit);
    a.load(off_arg(i));
    a.jump(JSET_K, mask, to, next);
    a.bind(next);
}

/// `if syscall == n && arg(i) != 0 { return action }`: the call is for the process itself only.
fn deny_arg_nonzero(a: &mut Asm, n: c_long, i: u32, to: Label) {
    let (hit, next) = (a.label(), a.label());
    a.load(OFF_NR);
    a.jump(JEQ_K, nr(n), hit, next);
    a.bind(hit);
    a.load(off_arg(i));
    a.jump(JEQ_K, 0, next, to);
    a.bind(next);
}

/// The engine process's sockets: `AF_UNIX` and nothing else (no `AF_INET`, `AF_INET6`, `AF_NETLINK`,
/// `AF_PACKET`, `AF_VSOCK`, ...). `socketpair` is held to the same domain, which is the only one it
/// can make anyway: the rule says so instead of relying on the kernel.
///
/// A datagram socket is refused too: `sendto` with an address on one reaches any path socket without
/// a `connect`, which would make [`UnixConnect::Never`] void. The engine's channels are
/// `SOCK_SEQPACKET` and `SOCK_STREAM`.
fn unix_only_rule(a: &mut Asm, x: &Exits) {
    for call in [libc::SYS_socket, libc::SYS_socketpair] {
        let (hit, unix, next) = (a.label(), a.label(), a.label());
        a.load(OFF_NR);
        a.jump(JEQ_K, nr(call), hit, next);
        a.bind(hit);
        a.load(off_arg(0));
        a.jump(JEQ_K, AF_UNIX, unix, x.eperm);
        a.bind(unix);
        // The type without its flags (`SOCK_NONBLOCK`, `SOCK_CLOEXEC`), and an **allow-list**: a
        // stream and a seqpacket socket only. `SOCK_RAW` of `AF_UNIX` is a datagram socket in the
        // kernel, so refusing `SOCK_DGRAM` alone left it open.
        let seqpacket = a.label();
        a.load(off_arg(1));
        a.and(SOCK_TYPE_MASK);
        a.jump(JEQ_K, SOCK_STREAM, x.allow, seqpacket);
        a.bind(seqpacket);
        a.jump(JEQ_K, SOCK_SEQPACKET, x.allow, x.eperm);
        a.bind(next);
    }
}

/// `if syscall == n && arg(i) != value { return action }`
fn deny_arg_ne(a: &mut Asm, n: c_long, i: u32, value: u32, to: Label) {
    let (hit, next) = (a.label(), a.label());
    a.load(OFF_NR);
    a.jump(JEQ_K, nr(n), hit, next);
    a.bind(hit);
    a.load(off_arg(i));
    a.jump(JEQ_K, value, next, to);
    a.bind(next);
}

/// `if syscall == n && arg(i) & mask == 0 { return action }`
fn deny_arg_unset(a: &mut Asm, n: c_long, i: u32, mask: u32, to: Label) {
    let (hit, next) = (a.label(), a.label());
    a.load(OFF_NR);
    a.jump(JEQ_K, nr(n), hit, next);
    a.bind(hit);
    a.load(off_arg(i));
    a.jump(JSET_K, mask, next, to);
    a.bind(next);
}

fn socket_rule(a: &mut Asm, x: &Exits, network: bool) {
    let (hit, next) = (a.label(), a.label());
    a.load(OFF_NR);
    a.jump(JEQ_K, nr(libc::SYS_socket), hit, next);
    a.bind(hit);
    if network {
        let netlink = a.label();
        let not_inet = a.label();
        let not_inet6 = a.label();
        a.load(off_arg(0));
        a.jump(JEQ_K, AF_INET, x.allow, not_inet);
        a.bind(not_inet);
        a.jump(JEQ_K, AF_INET6, x.allow, not_inet6);
        a.bind(not_inet6);
        a.jump(JEQ_K, AF_NETLINK, netlink, x.eperm);
        // Only the routing family (resolver and interface queries), never audit or uevents.
        a.bind(netlink);
        a.load(off_arg(2));
        a.jump(JEQ_K, NETLINK_ROUTE, x.allow, x.eperm);
    } else {
        a.goto(x.eperm);
    }
    a.bind(next);
}

/// The syscalls that are always denied (`EPERM`).
fn always() -> Vec<c_long> {
    let mut v = vec![
        libc::SYS_ptrace,
        libc::SYS_process_vm_readv,
        libc::SYS_process_vm_writev,
        libc::SYS_pidfd_getfd,
        libc::SYS_kcmp,
        libc::SYS_keyctl,
        libc::SYS_add_key,
        libc::SYS_request_key,
        libc::SYS_unshare,
        libc::SYS_setns,
        libc::SYS_mount,
        libc::SYS_umount2,
        libc::SYS_pivot_root,
        libc::SYS_chroot,
        libc::SYS_fsopen,
        libc::SYS_fsconfig,
        libc::SYS_fsmount,
        libc::SYS_fspick,
        libc::SYS_move_mount,
        libc::SYS_open_tree,
        libc::SYS_mount_setattr,
        libc::SYS_bpf,
        libc::SYS_perf_event_open,
        libc::SYS_userfaultfd,
        libc::SYS_io_uring_setup,
        libc::SYS_io_uring_enter,
        libc::SYS_io_uring_register,
        libc::SYS_open_by_handle_at,
        libc::SYS_init_module,
        libc::SYS_finit_module,
        libc::SYS_delete_module,
        libc::SYS_kexec_load,
        libc::SYS_reboot,
        libc::SYS_swapon,
        libc::SYS_swapoff,
        libc::SYS_acct,
        libc::SYS_settimeofday,
        libc::SYS_clock_settime,
        libc::SYS_sethostname,
        libc::SYS_setdomainname,
    ];
    #[cfg(target_arch = "x86_64")]
    v.extend([libc::SYS_iopl, libc::SYS_ioperm, libc::SYS_modify_ldt]);
    v
}

/// SysV and POSIX IPC, which only an IPC namespace makes private.
fn ipc() -> Vec<c_long> {
    let mut v = vec![
        libc::SYS_shmget,
        libc::SYS_shmat,
        libc::SYS_shmctl,
        libc::SYS_shmdt,
        libc::SYS_semget,
        libc::SYS_semop,
        libc::SYS_semctl,
        libc::SYS_semtimedop,
        libc::SYS_msgget,
        libc::SYS_msgsnd,
        libc::SYS_msgrcv,
        libc::SYS_msgctl,
        libc::SYS_mq_open,
        libc::SYS_mq_unlink,
    ];
    v.sort_unstable();
    v
}

/// The filter for `options`.
///
/// # Errors
///
/// A description when the program cannot be assembled (it cannot happen with a correct build).
pub fn build(options: &Options) -> Result<Vec<sock_filter>, String> {
    assemble(
        Sockets::Command {
            network: options.network,
        },
        options.regroup,
        options.sysv_ipc,
    )
}

/// The filter of an engine process (a host application's embedded browser engine, confined in place):
/// the command filter with the sockets changed to `AF_UNIX` only (a path socket, `socketpair`,
/// `SCM_RIGHTS` over either), threads and `PROT_EXEC` mappings allowed (the deny list never touched
/// them), and SysV and POSIX IPC denied, because there is no IPC namespace to make them private. Every
/// other denial of the table above holds.
///
/// # Errors
///
/// A description when the program cannot be assembled (it cannot happen with a correct build).
pub fn build_engine(connect: UnixConnect) -> Result<Vec<sock_filter>, String> {
    assemble(Sockets::UnixOnly { connect }, false, false)
}

/// Whether an engine process may `connect` to a unix socket **by path**.
///
/// Landlock (ABI 8, the newest this was written against) governs files, TCP, abstract sockets and
/// signals, but not `connect` to a path socket: with `AF_UNIX` allowed, only the user's file
/// permissions stop an engine from reaching `/run/user/<uid>/bus`, the keyring, `docker.sock` or an
/// agent socket. seccomp cannot read the address either. So the safe default closes `connect` whole,
/// and the host gives the engine its channel as a descriptor (`socketpair` and `SCM_RIGHTS`, or a
/// socket the engine itself `bind`s in the IPC directory and `accept`s on).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnixConnect {
    /// `connect` is refused (`EPERM`). The default; the only mode that can report `Full`.
    #[default]
    Never,
    /// `connect` is allowed, to any path socket the user's file permissions reach: what a
    /// connect-by-name channel (`ipc-channel`) needs. The sandbox then says `Partial`.
    Anywhere,
}

/// `fchmodat2`, `setxattrat` and `removexattrat`: numbers the same on every architecture (a libc that
/// is older than the kernel does not name them).
const SYS_FCHMODAT2: c_long = 452;
const SYS_SETXATTRAT: c_long = 463;
const SYS_REMOVEXATTRAT: c_long = 466;
/// `file_getattr` and `file_setattr` (the attributes of a file, by path).
const SYS_FILE_GETATTR: c_long = 468;
const SYS_FILE_SETATTR: c_long = 469;
/// The first system call number this filter does not know: a newer kernel's calls are not allowed by
/// default, they get `ENOSYS`.
const FIRST_UNKNOWN: u32 = 470;

/// `CLONE_THREAD`
const CLONE_THREAD: u32 = 0x0001_0000;

/// What an engine process may not do that a command may: change the metadata of a file by **path**
/// (Landlock does not govern it), watch files, change another process's scheduling, and make
/// anything but a thread. The calls on a descriptor stay: the descriptor can only come from an open
/// that Landlock allowed.
fn engine_denials(a: &mut Asm, x: &Exits) {
    let mut calls = vec![
        libc::SYS_fchmodat,
        SYS_FCHMODAT2,
        libc::SYS_fchownat,
        // The same on a descriptor: a read-only open is enough to change the mode of a file the user
        // owns, and the engine has no use for any of it. `utimensat` with no path is `futimens`.
        libc::SYS_fchmod,
        libc::SYS_fchown,
        libc::SYS_fsetxattr,
        libc::SYS_fremovexattr,
        libc::SYS_utimensat,
        libc::SYS_inotify_add_watch,
        libc::SYS_fanotify_mark,
        SYS_FILE_GETATTR,
        SYS_FILE_SETATTR,
        libc::SYS_setxattr,
        libc::SYS_lsetxattr,
        libc::SYS_removexattr,
        libc::SYS_lremovexattr,
        SYS_SETXATTRAT,
        SYS_REMOVEXATTRAT,
        libc::SYS_inotify_init1,
        libc::SYS_fanotify_init,
        libc::SYS_execve,
        libc::SYS_execveat,
    ];
    // The calls the second generation of architectures does not have.
    #[cfg(target_arch = "x86_64")]
    calls.extend([
        libc::SYS_chmod,
        libc::SYS_chown,
        libc::SYS_lchown,
        libc::SYS_utime,
        libc::SYS_utimes,
        libc::SYS_futimesat,
        libc::SYS_inotify_init,
        libc::SYS_fork,
        libc::SYS_vfork,
    ]);
    for n in calls {
        deny(a, n, x.eperm);
    }
    // A process makes threads, not processes.
    deny_arg_unset(a, libc::SYS_clone, 0, CLONE_THREAD, x.eperm);
    // Scheduling: only the process itself (`PRIO_PROCESS`, `IOPRIO_WHO_PROCESS` with `who` 0, or a pid
    // of 0). `PRIO_USER` would be every process of the user.
    deny_arg_nonzero(a, libc::SYS_setpriority, 0, x.eperm);
    deny_arg_nonzero(a, libc::SYS_setpriority, 1, x.eperm);
    deny_arg_ne(a, libc::SYS_ioprio_set, 0, IOPRIO_WHO_PROCESS, x.eperm);
    deny_arg_nonzero(a, libc::SYS_ioprio_set, 1, x.eperm);
    for n in [
        libc::SYS_sched_setaffinity,
        libc::SYS_sched_setscheduler,
        libc::SYS_sched_setparam,
        libc::SYS_sched_setattr,
    ] {
        deny_arg_nonzero(a, n, 0, x.eperm);
    }
}

const IOPRIO_WHO_PROCESS: u32 = 1;

/// Which sockets the filter lets a process make.
#[derive(Clone, Copy)]
enum Sockets {
    /// A command's: TCP and UDP only, and only when `network`.
    Command { network: bool },
    /// An engine's: `AF_UNIX` only.
    UnixOnly { connect: UnixConnect },
}

fn assemble(sockets: Sockets, regroup: bool, sysv_ipc: bool) -> Result<Vec<sock_filter>, String> {
    let mut a = Asm::default();
    let x = Exits {
        allow: a.label(),
        kill: a.label(),
        eperm: a.label(),
        enosys: a.label(),
    };
    // The architecture first: a call made through another ABI (`int 0x80`, x32) has other numbers,
    // so no rule below would match it.
    let ok = a.label();
    a.load(OFF_ARCH);
    a.jump(JEQ_K, NATIVE_ARCH, ok, x.kill);
    a.bind(ok);
    #[cfg(target_arch = "x86_64")]
    {
        let next = a.label();
        a.load(OFF_NR);
        a.jump(JGE_K, 0x4000_0000, x.kill, next);
        a.bind(next);
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = JGE_K;

    match sockets {
        Sockets::Command { network } => socket_rule(&mut a, &x, network),
        Sockets::UnixOnly { connect } => {
            unix_only_rule(&mut a, &x);
            if connect == UnixConnect::Never {
                deny(&mut a, libc::SYS_connect, x.eperm);
            }
        }
    }
    for n in always() {
        deny(&mut a, n, x.eperm);
    }
    if matches!(sockets, Sockets::UnixOnly { .. }) {
        engine_denials(&mut a, &x);
        // A call the table above does not know (a newer kernel's) is not allowed by default.
        let known = a.label();
        a.load(OFF_NR);
        a.jump(JGE_K, FIRST_UNKNOWN, x.enosys, known);
        a.bind(known);
    }
    deny(&mut a, libc::SYS_clone3, x.enosys);
    deny_arg_mask(&mut a, libc::SYS_clone, 0, CLONE_NEW_ANY, x.eperm);
    deny_arg_nonzero(&mut a, libc::SYS_prlimit64, 0, x.eperm);
    for request in [TIOCSTI, TIOCLINUX, TIOCCONS] {
        deny_arg_eq(&mut a, libc::SYS_ioctl, 1, request, x.eperm);
    }
    if !regroup {
        deny(&mut a, libc::SYS_setsid, x.eperm);
        deny(&mut a, libc::SYS_setpgid, x.eperm);
    }
    if !sysv_ipc {
        for n in ipc() {
            deny(&mut a, n, x.eperm);
        }
    }
    a.bind(x.allow);
    a.ret(ALLOW);
    a.bind(x.kill);
    a.ret(KILL_PROCESS);
    a.bind(x.eperm);
    a.ret(EPERM);
    a.bind(x.enosys);
    a.ret(ENOSYS);
    a.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A classic BPF interpreter for the few opcodes used, to prove the program's verdicts without
    /// installing it.
    fn run(prog: &[sock_filter], arch: u32, nr: u32, args: [u32; 6]) -> u32 {
        let load = |off: u32| -> u32 {
            match off {
                0 => nr,
                4 => arch,
                o if (16..64).contains(&o) && (o - 16) % 8 == 0 => args[((o - 16) / 8) as usize],
                _ => 0,
            }
        };
        let (mut pc, mut acc) = (0usize, 0u32);
        loop {
            let i = prog[pc];
            pc += 1;
            match i.code {
                LD_W_ABS => acc = load(i.k),
                RET_K => return i.k,
                AND_K => acc &= i.k,
                JA_K => pc += i.k as usize,
                JEQ_K | JSET_K | JGE_K => {
                    let t = match i.code {
                        JEQ_K => acc == i.k,
                        JSET_K => acc & i.k != 0,
                        _ => acc >= i.k,
                    };
                    pc += usize::from(if t { i.jt } else { i.jf });
                }
                other => panic!("opcode {other:#x}"),
            }
        }
    }

    fn verdict(o: Options, n: c_long, args: [u32; 6]) -> u32 {
        run(&build(&o).unwrap(), NATIVE_ARCH, nr(n), args)
    }

    const OFF: Options = Options {
        network: false,
        regroup: true,
        sysv_ipc: true,
    };

    #[test]
    fn the_other_architecture_is_killed() {
        let p = build(&OFF).unwrap();
        assert_eq!(
            run(&p, 0x4000_0003, nr(libc::SYS_getpid), [0; 6]),
            KILL_PROCESS
        );
    }

    #[test]
    #[cfg(target_arch = "x86_64")]
    fn an_x32_number_is_killed() {
        let p = build(&OFF).unwrap();
        assert_eq!(
            run(&p, NATIVE_ARCH, 0x4000_0000 | nr(libc::SYS_getpid), [0; 6]),
            KILL_PROCESS
        );
    }

    #[test]
    fn a_plain_call_is_allowed() {
        assert_eq!(verdict(OFF, libc::SYS_getpid, [0; 6]), ALLOW);
        assert_eq!(
            verdict(OFF, libc::SYS_socketpair, [1, 1, 0, 0, 0, 0]),
            ALLOW
        );
    }

    #[test]
    fn no_socket_without_the_network_and_only_inet_with_it() {
        let unix = [1, 1, 0, 0, 0, 0];
        let tcp = [2, 1, 0, 0, 0, 0];
        assert_eq!(verdict(OFF, libc::SYS_socket, tcp), EPERM);
        let on = Options {
            network: true,
            ..OFF
        };
        assert_eq!(verdict(on, libc::SYS_socket, tcp), ALLOW);
        assert_eq!(verdict(on, libc::SYS_socket, [10, 1, 0, 0, 0, 0]), ALLOW);
        assert_eq!(verdict(on, libc::SYS_socket, unix), EPERM);
        assert_eq!(verdict(on, libc::SYS_socket, [40, 1, 0, 0, 0, 0]), EPERM);
        assert_eq!(verdict(on, libc::SYS_socket, [16, 3, 0, 0, 0, 0]), ALLOW);
        assert_eq!(verdict(on, libc::SYS_socket, [16, 3, 9, 0, 0, 0]), EPERM);
    }

    #[test]
    fn ptrace_and_namespaces_are_denied() {
        for n in [
            libc::SYS_ptrace,
            libc::SYS_unshare,
            libc::SYS_mount,
            libc::SYS_keyctl,
        ] {
            assert_eq!(verdict(OFF, n, [0; 6]), EPERM, "{n}");
        }
        assert_eq!(verdict(OFF, libc::SYS_clone3, [0; 6]), ENOSYS);
        assert_eq!(
            verdict(OFF, libc::SYS_clone, [0x1000_0000, 0, 0, 0, 0, 0]),
            EPERM
        );
        assert_eq!(
            verdict(OFF, libc::SYS_clone, [0x0001_0000, 0, 0, 0, 0, 0]),
            ALLOW
        );
    }

    #[test]
    fn tiocsti_is_denied_and_other_ioctls_are_not() {
        assert_eq!(
            verdict(OFF, libc::SYS_ioctl, [0, 0x5412, 0, 0, 0, 0]),
            EPERM
        );
        assert_eq!(
            verdict(OFF, libc::SYS_ioctl, [0, 0x5401, 0, 0, 0, 0]),
            ALLOW
        );
    }

    #[test]
    fn setsid_only_when_a_namespace_does_not_hold_the_group() {
        assert_eq!(verdict(OFF, libc::SYS_setsid, [0; 6]), ALLOW);
        let held = Options {
            regroup: false,
            ..OFF
        };
        assert_eq!(verdict(held, libc::SYS_setsid, [0; 6]), EPERM);
        assert_eq!(verdict(held, libc::SYS_setpgid, [0; 6]), EPERM);
    }

    #[test]
    fn sysv_ipc_only_without_an_ipc_namespace() {
        assert_eq!(verdict(OFF, libc::SYS_shmat, [0; 6]), ALLOW);
        let held = Options {
            sysv_ipc: false,
            ..OFF
        };
        assert_eq!(verdict(held, libc::SYS_shmat, [0; 6]), EPERM);
        assert_eq!(verdict(held, libc::SYS_msgget, [0; 6]), EPERM);
    }

    #[test]
    fn prlimit_of_another_process_is_denied() {
        assert_eq!(verdict(OFF, libc::SYS_prlimit64, [0; 6]), ALLOW);
        assert_eq!(
            verdict(OFF, libc::SYS_prlimit64, [1234, 0, 0, 0, 0, 0]),
            EPERM
        );
    }

    fn engine(n: c_long, args: [u32; 6]) -> u32 {
        run(
            &build_engine(UnixConnect::Never).unwrap(),
            NATIVE_ARCH,
            nr(n),
            args,
        )
    }

    #[test]
    fn the_engine_makes_unix_sockets_and_no_other() {
        assert_eq!(engine(libc::SYS_socket, [1, 1, 0, 0, 0, 0]), ALLOW);
        assert_eq!(engine(libc::SYS_socketpair, [1, 1, 0, 0, 0, 0]), ALLOW);
        // AF_INET, AF_INET6, AF_NETLINK, AF_PACKET, AF_VSOCK
        for domain in [2, 10, 16, 17, 40] {
            assert_eq!(
                engine(libc::SYS_socket, [domain, 1, 0, 0, 0, 0]),
                EPERM,
                "{domain}"
            );
            assert_eq!(
                engine(libc::SYS_socketpair, [domain, 1, 0, 0, 0, 0]),
                EPERM,
                "{domain}"
            );
        }
    }

    #[test]
    fn the_engine_makes_no_datagram_socket_and_connects_only_when_told() {
        let flags = 0x8_0800;
        for kind in [2, 2 | flags] {
            assert_eq!(engine(libc::SYS_socket, [1, kind, 0, 0, 0, 0]), EPERM);
            assert_eq!(engine(libc::SYS_socketpair, [1, kind, 0, 0, 0, 0]), EPERM);
        }
        // SOCK_STREAM and SOCK_SEQPACKET, with and without flags
        for kind in [1, 5, 5 | flags, 1 | 0x8_0000] {
            assert_eq!(engine(libc::SYS_socket, [1, kind, 0, 0, 0, 0]), ALLOW);
            assert_eq!(engine(libc::SYS_socketpair, [1, kind, 0, 0, 0, 0]), ALLOW);
        }
        assert_eq!(engine(libc::SYS_connect, [3, 0, 0, 0, 0, 0]), EPERM);
        let open = build_engine(UnixConnect::Anywhere).unwrap();
        assert_eq!(
            run(
                &open,
                NATIVE_ARCH,
                nr(libc::SYS_connect),
                [3, 0, 0, 0, 0, 0]
            ),
            ALLOW
        );
        // the other denials hold in this mode too
        assert_eq!(run(&open, NATIVE_ARCH, nr(libc::SYS_ptrace), [0; 6]), EPERM);
        assert_eq!(
            run(&open, NATIVE_ARCH, nr(libc::SYS_socket), [2, 1, 0, 0, 0, 0]),
            EPERM
        );
    }

    #[test]
    fn the_engine_keeps_threads_and_message_passing_and_loses_the_rest() {
        for n in [
            libc::SYS_futex,
            libc::SYS_sendmsg,
            libc::SYS_recvmsg,
            libc::SYS_sendmmsg,
            libc::SYS_recvmmsg,
            libc::SYS_memfd_create,
            libc::SYS_mprotect,
            libc::SYS_mmap,
            libc::SYS_epoll_wait,
            libc::SYS_eventfd2,
            libc::SYS_timerfd_create,
            libc::SYS_pipe2,
            libc::SYS_madvise,
            libc::SYS_sched_getaffinity,
            libc::SYS_getrandom,
            libc::SYS_sigaltstack,
            libc::SYS_prctl,
        ] {
            assert_eq!(engine(n, [0; 6]), ALLOW, "{n}");
        }
        // a thread: CLONE_VM | CLONE_FS | CLONE_FILES | CLONE_SIGHAND | CLONE_THREAD | ...
        assert_eq!(
            engine(libc::SYS_clone, [0x0003_d0f00, 0, 0, 0, 0, 0]),
            ALLOW
        );
        for n in [
            libc::SYS_ptrace,
            libc::SYS_keyctl,
            libc::SYS_add_key,
            libc::SYS_mount,
            libc::SYS_setns,
            libc::SYS_unshare,
            libc::SYS_bpf,
            libc::SYS_perf_event_open,
            libc::SYS_io_uring_setup,
            libc::SYS_userfaultfd,
            libc::SYS_process_vm_readv,
            libc::SYS_process_vm_writev,
            libc::SYS_open_by_handle_at,
            libc::SYS_kexec_load,
            libc::SYS_shmget,
        ] {
            assert_eq!(engine(n, [0; 6]), EPERM, "{n}");
        }
        assert_eq!(engine(libc::SYS_clone, [0x1000_0000, 0, 0, 0, 0, 0]), EPERM);
        assert_eq!(engine(libc::SYS_clone3, [0; 6]), ENOSYS);
        assert_eq!(engine(libc::SYS_ioctl, [0, 0x5412, 0, 0, 0, 0]), EPERM);
        assert_eq!(engine(libc::SYS_prlimit64, [0; 6]), ALLOW);
        assert_eq!(engine(libc::SYS_prlimit64, [7, 0, 0, 0, 0, 0]), EPERM);
        let p = build_engine(UnixConnect::Never).unwrap();
        assert_eq!(
            run(&p, 0x4000_0003, nr(libc::SYS_getpid), [0; 6]),
            KILL_PROCESS
        );
    }

    #[test]
    fn only_stream_and_seqpacket_unix_sockets_are_made() {
        let flags = 0x8_0800;
        // 2 datagram, 3 raw (a datagram socket in the kernel), 6 rdm, 4 and 10 unknown
        for kind in [2, 3, 4, 6, 10, 3 | flags, 2 | flags] {
            assert_eq!(
                engine(libc::SYS_socket, [1, kind, 0, 0, 0, 0]),
                EPERM,
                "{kind}"
            );
            assert_eq!(
                engine(libc::SYS_socketpair, [1, kind, 0, 0, 0, 0]),
                EPERM,
                "{kind}"
            );
        }
        for kind in [1, 5, 1 | flags, 5 | flags] {
            assert_eq!(
                engine(libc::SYS_socket, [1, kind, 0, 0, 0, 0]),
                ALLOW,
                "{kind}"
            );
        }
    }

    #[test]
    fn the_engine_changes_no_metadata_and_watches_no_file() {
        #[cfg(target_arch = "x86_64")]
        let legacy = [
            libc::SYS_chmod,
            libc::SYS_chown,
            libc::SYS_lchown,
            libc::SYS_utime,
            libc::SYS_utimes,
            libc::SYS_futimesat,
            libc::SYS_inotify_init,
        ];
        #[cfg(not(target_arch = "x86_64"))]
        let legacy: [c_long; 0] = [];
        for n in legacy.into_iter().chain([
            libc::SYS_fchmodat,
            SYS_FCHMODAT2,
            libc::SYS_fchownat,
            libc::SYS_setxattr,
            libc::SYS_lsetxattr,
            libc::SYS_removexattr,
            libc::SYS_lremovexattr,
            SYS_SETXATTRAT,
            SYS_REMOVEXATTRAT,
            // on a descriptor, too: a read-only descriptor of a file the user owns is enough
            libc::SYS_fchmod,
            libc::SYS_fchown,
            libc::SYS_fsetxattr,
            libc::SYS_fremovexattr,
            libc::SYS_utimensat,
            SYS_FILE_GETATTR,
            SYS_FILE_SETATTR,
            libc::SYS_inotify_init1,
            libc::SYS_inotify_add_watch,
            libc::SYS_fanotify_init,
            libc::SYS_fanotify_mark,
        ]) {
            assert_eq!(engine(n, [0; 6]), EPERM, "{n}");
            // whatever the arguments: `utimensat(fd, NULL, ...)` is `futimens`
            assert_eq!(engine(n, [3, 0, 0, 0, 0, 0]), EPERM, "{n}");
        }
    }

    #[test]
    fn the_command_filter_needs_no_trampoline_and_the_engines_does() {
        let command = build(&OFF).unwrap();
        assert!(command.iter().all(|i| i.code != JA_K));
        let engine = build_engine(UnixConnect::Never).unwrap();
        assert!(engine.iter().any(|i| i.code == JA_K));
        assert!(engine.len() < 4096);
    }

    #[test]
    fn a_call_the_filter_does_not_know_is_not_allowed() {
        assert_eq!(engine(470, [0; 6]), ENOSYS);
        assert_eq!(engine(471, [0; 6]), ENOSYS);
        assert_eq!(engine(1000, [0; 6]), ENOSYS);
        // the last one it knows is a refusal of its own, and the command filter is as it was
        assert_eq!(engine(469, [0; 6]), EPERM);
        assert_eq!(verdict(OFF, 470, [0; 6]), ALLOW);
        assert_eq!(verdict(OFF, 1000, [0; 6]), ALLOW);
    }

    #[test]
    fn the_engine_schedules_only_itself() {
        // setpriority(which, who, prio): PRIO_PROCESS (0) and who 0 only
        assert_eq!(engine(libc::SYS_setpriority, [0, 0, 5, 0, 0, 0]), ALLOW);
        assert_eq!(engine(libc::SYS_setpriority, [0, 1234, 5, 0, 0, 0]), EPERM);
        assert_eq!(engine(libc::SYS_setpriority, [2, 0, 5, 0, 0, 0]), EPERM);
        // ioprio_set(which, who, ioprio): IOPRIO_WHO_PROCESS (1) and who 0 only
        assert_eq!(engine(libc::SYS_ioprio_set, [1, 0, 0, 0, 0, 0]), ALLOW);
        assert_eq!(engine(libc::SYS_ioprio_set, [1, 1234, 0, 0, 0, 0]), EPERM);
        assert_eq!(engine(libc::SYS_ioprio_set, [3, 0, 0, 0, 0, 0]), EPERM);
        for n in [
            libc::SYS_sched_setaffinity,
            libc::SYS_sched_setscheduler,
            libc::SYS_sched_setparam,
            libc::SYS_sched_setattr,
        ] {
            assert_eq!(engine(n, [0, 0, 0, 0, 0, 0]), ALLOW, "{n}");
            assert_eq!(engine(n, [1234, 0, 0, 0, 0, 0]), EPERM, "{n}");
        }
    }

    #[test]
    fn the_engine_makes_threads_and_no_process() {
        // a thread
        assert_eq!(engine(libc::SYS_clone, [0x003d_0f00, 0, 0, 0, 0, 0]), ALLOW);
        // a fork: SIGCHLD and no CLONE_THREAD; and a vfork-shaped clone
        assert_eq!(engine(libc::SYS_clone, [0x11, 0, 0, 0, 0, 0]), EPERM);
        assert_eq!(engine(libc::SYS_clone, [0x4111, 0, 0, 0, 0, 0]), EPERM);
        for n in [libc::SYS_execve, libc::SYS_execveat] {
            assert_eq!(engine(n, [0; 6]), EPERM, "{n}");
        }
        #[cfg(target_arch = "x86_64")]
        for n in [libc::SYS_fork, libc::SYS_vfork] {
            assert_eq!(engine(n, [0; 6]), EPERM, "{n}");
        }
        for n in [libc::SYS_setsid, libc::SYS_setpgid] {
            assert_eq!(engine(n, [0; 6]), EPERM, "{n}");
        }
        // and the command filter is as it was: it forks and execs
        assert_eq!(verdict(OFF, libc::SYS_execve, [0; 6]), ALLOW);
        assert_eq!(verdict(OFF, libc::SYS_fchmodat, [0; 6]), ALLOW);
    }
}
