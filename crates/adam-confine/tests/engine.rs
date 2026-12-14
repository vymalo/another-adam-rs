//! The "engine process" profile, attacked: a browser engine's content process after `engine::apply`.
//!
//! Landlock and seccomp cannot be undone, so each case runs in a child: this test binary started again
//! with `ADAM_ENGINE_CASE` set, which applies the profile to itself and then tries what a hostile page
//! would. Run with `ADAM_TEST_REQUIRE_SANDBOX` set (CI does) so a kernel without Landlock fails the tests
//! instead of skipping them.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;

use adam_confine::engine::{self, Profile};

const CASE: &str = "ADAM_ENGINE_CASE";
const DIR: &str = "ADAM_ENGINE_DIR";

fn required() -> bool {
    std::env::var("ADAM_TEST_REQUIRE_SANDBOX").is_ok_and(|v| !v.is_empty())
}

/// Runs the case `name` in a child of this binary; `None` when the kernel has no Landlock and the machine
/// is not required to.
fn run_case(name: &str) -> Option<(bool, String)> {
    if adam_confine::helper::landlock_abi() == 0 {
        assert!(
            !required(),
            "ADAM_TEST_REQUIRE_SANDBOX is set but this kernel has no Landlock"
        );
        return None;
    }
    let dir = tempfile::Builder::new()
        .prefix("adam-engine")
        .tempdir()
        .unwrap();
    for d in ["home/.ssh", "shared", "system"] {
        std::fs::create_dir_all(dir.path().join(d)).unwrap();
    }
    std::fs::write(dir.path().join("home/.ssh/id"), "PRIVATE").unwrap();
    std::fs::write(dir.path().join("system/lib.so"), "LIB").unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--nocapture", "--test-threads", "1"])
        .env(CASE, name)
        .env(DIR, dir.path())
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    Some((out.status.success(), text))
}

fn expect_ok(name: &str) {
    if let Some((ok, text)) = run_case(name) {
        assert!(ok, "case {name} failed:\n{text}");
    }
}

#[test]
fn an_inet_socket_is_refused_and_a_unix_one_is_not() {
    expect_ok("sockets");
}

#[test]
fn a_write_in_the_home_folder_is_refused_and_the_shared_folder_is_writable() {
    expect_ok("files");
}

#[test]
fn a_unix_socketpair_passes_messages_and_a_descriptor() {
    expect_ok("ipc");
}

#[test]
fn a_process_cannot_be_made_but_a_thread_can() {
    expect_ok("processes");
}

#[test]
fn the_profile_is_irrevocable() {
    expect_ok("sticky");
}

// ---- the child ----

fn dir() -> PathBuf {
    PathBuf::from(std::env::var(DIR).unwrap())
}

fn profile(d: &Path) -> Profile {
    Profile::new()
        .read(d.join("system"))
        .read_write(d.join("shared"))
}

fn errno_of(r: i32) -> Option<i32> {
    (r < 0).then(|| std::io::Error::last_os_error().raw_os_error().unwrap())
}

fn socket(domain: i32) -> Option<i32> {
    // SAFETY: plain integer arguments.
    let fd = unsafe { libc::socket(domain, libc::SOCK_STREAM, 0) };
    errno_of(fd)
}

/// Not a test of its own: the body of a child run by [`run_case`]. Under a plain `cargo test` it does nothing.
#[test]
fn child() {
    let Ok(case) = std::env::var(CASE) else {
        return;
    };
    let d = dir();
    // What a content process has before it is restricted: the listener the app made, and its own place.
    let listener = UnixListener::bind(d.join("shared/ipc.sock")).unwrap();
    // The app's side of the socket runs in its own thread, which the profile (applied to this one) does not hold.
    let app = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut b = [0u8; 4];
        s.read_exact(&mut b).unwrap();
        b
    });
    let applied = engine::apply(&profile(&d)).expect("apply");
    assert!(applied.landlock_abi >= 1);
    match case.as_str() {
        "sockets" => {
            assert_eq!(socket(libc::AF_INET), Some(libc::EPERM), "AF_INET");
            assert_eq!(socket(libc::AF_INET6), Some(libc::EPERM), "AF_INET6");
            assert_eq!(socket(libc::AF_NETLINK), Some(libc::EPERM), "AF_NETLINK");
            assert_eq!(socket(libc::AF_PACKET), Some(libc::EPERM), "AF_PACKET");
            assert_eq!(socket(libc::AF_UNIX), None, "AF_UNIX");
            // `connect` to the app's listener works, as ipc-channel's does.
            let mut c = UnixStream::connect(d.join("shared/ipc.sock")).unwrap();
            c.write_all(b"ping").unwrap();
            assert_eq!(&app.join().unwrap(), b"ping");
            // A listener of its own is not what a content process needs.
            assert!(
                UnixListener::bind(d.join("shared/own.sock")).is_err(),
                "bind"
            );
        }
        "files" => {
            assert!(
                std::fs::write(d.join("home/.ssh/new"), "x").is_err(),
                "write in home"
            );
            assert!(
                std::fs::write(d.join("home/.ssh/id"), "x").is_err(),
                "overwrite in home"
            );
            assert!(std::fs::read(d.join("home/.ssh/id")).is_err(), "read home");
            assert!(std::fs::read_dir(d.join("home")).is_err(), "list home");
            assert!(
                std::fs::write(d.join("system/lib.so"), "x").is_err(),
                "write in a read-only dir"
            );
            assert!(
                std::fs::write(d.join("system/new"), "x").is_err(),
                "create in a read-only dir"
            );
            assert_eq!(std::fs::read(d.join("system/lib.so")).unwrap(), b"LIB");
            std::fs::write(d.join("shared/file"), "ok").unwrap();
            assert_eq!(std::fs::read(d.join("shared/file")).unwrap(), b"ok");
            assert!(std::fs::read("/etc/passwd").is_err(), "read /etc");
        }
        "ipc" => {
            let (a, b) = UnixStream::pair().unwrap();
            // An fd travels in a message (SCM_RIGHTS), as the engine's shared memory does.
            let file = std::fs::File::open(d.join("system/lib.so")).unwrap();
            send_fd(a.as_raw_fd(), file.as_raw_fd());
            let got = recv_fd(b.as_raw_fd());
            let mut text = String::new();
            std::fs::File::from(got).read_to_string(&mut text).unwrap();
            assert_eq!(text, "LIB");
            // A shared-memory region, as `memfd_create` makes for a large message.
            // SAFETY: a name and flags.
            let m = unsafe { libc::memfd_create(c"x".as_ptr(), libc::MFD_CLOEXEC) };
            assert!(m >= 0, "memfd_create");
            // SAFETY: owned fresh above.
            drop(unsafe { OwnedFd::from_raw_fd(m) });
        }
        "processes" => {
            assert!(
                Command::new("/bin/true").status().is_err(),
                "a process was made"
            );
            std::thread::spawn(|| 7).join().unwrap();
        }
        "sticky" => {
            // Nothing can loosen it: no new filter that allows, no new privileges.
            // SAFETY: no pointer.
            assert_eq!(
                unsafe { libc::prctl(libc::PR_GET_NO_NEW_PRIVS, 0, 0, 0, 0) },
                1
            );
            // SAFETY: a raw call that must be refused.
            let r = unsafe { libc::syscall(libc::SYS_ptrace, 0, 0, 0, 0) };
            assert_eq!(
                errno_of(i32::try_from(r).unwrap()),
                Some(libc::EPERM),
                "ptrace"
            );
            // SAFETY: a raw call that must be refused.
            let r = unsafe { libc::syscall(libc::SYS_unshare, libc::CLONE_NEWUSER) };
            assert_eq!(
                errno_of(i32::try_from(r).unwrap()),
                Some(libc::EPERM),
                "unshare"
            );
        }
        other => panic!("no case {other}"),
    }
}

fn send_fd(sock: i32, fd: i32) {
    // SAFETY: a control message laid out as `cmsg(3)` describes, in a buffer that outlives the call.
    unsafe {
        let mut byte = 1u8;
        let mut iov = libc::iovec {
            iov_base: (&raw mut byte).cast(),
            iov_len: 1,
        };
        let mut buf = [0u8; 64];
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &raw mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = buf.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(4) as _;
        let c = libc::CMSG_FIRSTHDR(&raw const msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(4) as _;
        std::ptr::copy_nonoverlapping((&raw const fd).cast::<u8>(), libc::CMSG_DATA(c), 4);
        assert_eq!(libc::sendmsg(sock, &raw const msg, 0), 1, "sendmsg");
    }
}

fn recv_fd(sock: i32) -> OwnedFd {
    // SAFETY: as `send_fd`; the descriptor received is ours.
    unsafe {
        let mut byte = 0u8;
        let mut iov = libc::iovec {
            iov_base: (&raw mut byte).cast(),
            iov_len: 1,
        };
        let mut buf = [0u8; 64];
        let mut msg: libc::msghdr = std::mem::zeroed();
        msg.msg_iov = &raw mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = buf.as_mut_ptr().cast();
        msg.msg_controllen = libc::CMSG_SPACE(4) as _;
        assert_eq!(libc::recvmsg(sock, &raw mut msg, 0), 1, "recvmsg");
        let c = libc::CMSG_FIRSTHDR(&raw const msg);
        let mut fd = -1i32;
        std::ptr::copy_nonoverlapping(libc::CMSG_DATA(c), (&raw mut fd).cast::<u8>(), 4);
        OwnedFd::from_raw_fd(fd)
    }
}
