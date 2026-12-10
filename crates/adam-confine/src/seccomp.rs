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

const OFF_NR: u32 = 0;
const OFF_ARCH: u32 = 4;
const fn off_arg(i: u32) -> u32 {
    16 + 8 * i
}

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

    fn finish(mut self) -> Result<Vec<sock_filter>, String> {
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

    socket_rule(&mut a, &x, options.network);
    for n in always() {
        deny(&mut a, n, x.eperm);
    }
    deny(&mut a, libc::SYS_clone3, x.enosys);
    deny_arg_mask(&mut a, libc::SYS_clone, 0, CLONE_NEW_ANY, x.eperm);
    deny_arg_nonzero(&mut a, libc::SYS_prlimit64, 0, x.eperm);
    for request in [TIOCSTI, TIOCLINUX, TIOCCONS] {
        deny_arg_eq(&mut a, libc::SYS_ioctl, 1, request, x.eperm);
    }
    if !options.regroup {
        deny(&mut a, libc::SYS_setsid, x.eperm);
        deny(&mut a, libc::SYS_setpgid, x.eperm);
    }
    if !options.sysv_ipc {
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
}
