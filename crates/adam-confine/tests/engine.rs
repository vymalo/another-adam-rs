//! The engine-process profile, attacked.
//!
//! The profile confines the process that calls it, so a test cannot enter it itself (the test binary
//! has threads, and would confine every other test). Each case runs `adam-sandbox-exec
//! --engine-check`: a single-threaded process that enters the real profile with
//! `Sandbox::enter_current_process`, then tries what the profile must stop and allow, and prints one
//! `name=value` line for each. Every escape is shown **twice**: without the layer that stops it
//! (it must work: the test can go red) and with it (it must fail).
//!
//! Run with `ADAM_TEST_REQUIRE_SANDBOX=1` (CI does) so that a machine without Landlock ABI 6 and
//! seccomp fails the tests instead of skipping them.
#![cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::net::TcpListener;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::PathBuf;
use std::process::Command;

use adam_confine::sandbox::Guard;
use adam_confine::{EngineProfile, Sandbox, UnixConnect};
use adam_workspace::Isolation;

const HELPER: &str = env!("CARGO_BIN_EXE_adam-sandbox-exec");

fn required() -> bool {
    std::env::var("ADAM_TEST_REQUIRE_SANDBOX").is_ok_and(|v| !v.is_empty())
}

/// Landlock of ABI 6 and seccomp, found by the helper itself.
fn capable() -> bool {
    let out = Command::new(HELPER).arg("--probe").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let ok = text.contains("seccomp=1")
        && text
            .split_whitespace()
            .find_map(|w| w.strip_prefix("landlock="))
            .and_then(|v| v.parse::<u32>().ok())
            .is_some_and(|v| v >= 6);
    assert!(
        ok || !required(),
        "ADAM_TEST_REQUIRE_SANDBOX is set but this machine has no Landlock ABI 6 and seccomp: {text}"
    );
    if !ok {
        println!("::warning title=engine test skipped::no Landlock ABI 6 and seccomp here: {text}");
    }
    ok
}

/// What the engine must not reach, made by the test, and the directories the profile grants.
struct Fx {
    base: tempfile::TempDir,
    tcp: TcpListener,
    _abstract: UnixListener,
    abstract_name: String,
    _foreign: UnixListener,
}

impl Fx {
    fn new() -> Self {
        let base = tempfile::Builder::new()
            .prefix("adam-eng")
            .tempdir()
            .unwrap();
        for d in ["ipc", "tmp", "foreign"] {
            std::fs::create_dir(base.path().join(d)).unwrap();
            // Like the directories a host makes: the profile refuses one others can write to.
            std::fs::set_permissions(
                base.path().join(d),
                std::os::unix::fs::PermissionsExt::from_mode(0o700),
            )
            .unwrap();
        }
        std::fs::write(base.path().join("canary"), "SECRET").unwrap();
        let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
        tcp.set_nonblocking(true).unwrap();
        let abstract_name = format!("adam-engine-test-{}-{}", std::process::id(), rand_tag());
        let addr = SocketAddr::from_abstract_name(abstract_name.as_bytes()).unwrap();
        let abstract_listener = UnixListener::bind_addr(&addr).unwrap();
        let foreign = UnixListener::bind(base.path().join("foreign/sock")).unwrap();
        Self {
            base,
            tcp,
            _abstract: abstract_listener,
            abstract_name,
            _foreign: foreign,
        }
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.base.path().join(rel)
    }

    fn command(&self) -> Command {
        let mut c = Command::new(HELPER);
        c.arg("--engine-check")
            .arg("--ipc")
            .arg(self.p("ipc"))
            .arg("--tmp")
            .arg(self.p("tmp"))
            .arg("--canary")
            .arg(self.p("canary"))
            .arg("--tcp-port")
            .arg(self.tcp.local_addr().unwrap().port().to_string())
            .arg("--abstract")
            .arg(&self.abstract_name)
            .arg("--foreign")
            .arg(self.p("foreign/sock"))
            .env_clear();
        c
    }

    /// The report of the canary run with `flags`, or the refusal.
    fn run(&self, flags: &[&str]) -> Result<BTreeMap<String, String>, Refused> {
        let out = self.command().args(flags).output().unwrap();
        if !out.status.success() {
            return Err(Refused {
                code: out.status.code(),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            });
        }
        Ok(String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect())
    }

    /// Whether anything connected to the TCP listener the engine must not reach.
    fn tcp_was_reached(&self) -> bool {
        self.tcp.accept().is_ok()
    }

    fn profile(&self) -> EngineProfile {
        EngineProfile::new(self.p("ipc"))
            .with_private_tmp(self.p("tmp"))
            .with_helper(HELPER)
    }
}

fn rand_tag() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

#[derive(Debug)]
struct Refused {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn get<'a>(r: &'a BTreeMap<String, String>, k: &str) -> &'a str {
    r.get(k)
        .unwrap_or_else(|| panic!("{k} not reported: {r:?}"))
}

// --- the four canaries the profile is judged by -------------------------------------------------

/// (a) a file outside the allowed paths cannot be opened, made or read through `/etc` or `/tmp`.
#[test]
fn a_file_outside_the_allowed_paths_cannot_be_opened() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    // Without Landlock the canary opens: the test can go red.
    let r = fx.run(&["--no-landlock"]).unwrap();
    assert_eq!(get(&r, "canary_read"), "ok");
    assert_eq!(get(&r, "canary_write"), "ok");
    assert_eq!(get(&r, "etc_passwd"), "ok");
    assert_eq!(get(&r, "tmp_write"), "ok");
    // With it, none does; and what the engine needs still works.
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "canary_read"), "EACCES", "{r:?}");
    assert_eq!(get(&r, "canary_write"), "EACCES");
    assert_eq!(get(&r, "etc_passwd"), "EACCES");
    assert_eq!(get(&r, "tmp_write"), "EACCES");
    assert_eq!(get(&r, "usr_read"), "ok");
    assert_eq!(get(&r, "proc_self_read"), "ok");
    assert_eq!(get(&r, "ipc_socket"), "ok");
}

/// (b) TCP cannot be reached, by either layer alone.
#[test]
fn tcp_cannot_be_connected() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    // No layer: the control. The connection reaches the listener.
    let r = fx.run(&["--no-landlock", "--no-seccomp"]).unwrap();
    assert_eq!(get(&r, "tcp_socket"), "ok");
    assert_eq!(get(&r, "tcp_connect"), "ok");
    assert!(
        fx.tcp_was_reached(),
        "the control did not reach the listener"
    );
    // seccomp alone: no TCP socket can be made, and none that exists may connect.
    let r = fx.run(&["--no-landlock"]).unwrap();
    assert_eq!(get(&r, "tcp_socket"), "EPERM");
    assert_eq!(get(&r, "netlink_socket"), "EPERM");
    assert_eq!(get(&r, "packet_socket"), "EPERM");
    assert_eq!(get(&r, "tcp_connect"), "EPERM");
    assert!(!fx.tcp_was_reached());
    // Landlock alone: a socket (one made before the profile) can neither bind nor connect.
    let r = fx.run(&["--no-seccomp"]).unwrap();
    assert_eq!(get(&r, "tcp_bind"), "EACCES");
    assert_eq!(get(&r, "tcp_connect"), "EACCES");
    assert!(!fx.tcp_was_reached());
    // Both: the profile.
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "tcp_socket"), "EPERM");
    assert_eq!(get(&r, "tcp_bind"), "EACCES");
    assert_eq!(get(&r, "tcp_connect"), "EPERM");
    assert!(!fx.tcp_was_reached());
    // Without Landlock, a pre-opened socket can bind: the layer is what stops it.
    let r = fx.run(&["--no-landlock"]).unwrap();
    assert_eq!(get(&r, "tcp_bind"), "ok");
}

/// (c) a descriptor passes over a unix socket pair, and over a path socket when `connect` is
/// allowed; and a path socket outside the IPC directory is not reachable unless it is.
#[test]
fn a_descriptor_passes_over_a_unix_socket() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "socketpair_fd_pass"), "ok", "{r:?}");
    // The profile's default: `connect` is closed, so no path socket of the user's is reachable.
    assert_eq!(get(&r, "foreign_connect"), "EPERM");
    assert_eq!(get(&r, "dgram_socket"), "EPERM");
    // The control: without seccomp the foreign socket is reachable.
    let r = fx.run(&["--no-seccomp"]).unwrap();
    assert_eq!(get(&r, "foreign_connect"), "ok");
    // `Anywhere`: the channel the host asked for works, and the hole is real and reported.
    // (a SOCK_SEQPACKET server and client, as `ipc-channel` makes them on Linux)
    let r = fx.run(&["--connect"]).unwrap();
    assert_eq!(get(&r, "path_socket_fd_pass"), "ok", "{r:?}");
    assert_eq!(get(&r, "seqpacket_socket"), "ok");
    assert_eq!(get(&r, "socketpair_fd_pass"), "ok");
    assert_eq!(get(&r, "foreign_connect"), "ok");
}

/// (d) `ptrace` is refused, and so are the other calls the filter closes.
#[test]
fn ptrace_is_refused() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&["--no-seccomp"]).unwrap();
    assert_eq!(
        get(&r, "ptrace"),
        "ok",
        "the control must be able to ptrace"
    );
    assert_eq!(get(&r, "keyctl"), "ok");
    assert_eq!(get(&r, "unshare"), "ok");
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "ptrace"), "EPERM");
    assert_eq!(get(&r, "keyctl"), "EPERM");
    assert_eq!(get(&r, "unshare"), "EPERM");
}

/// What the engine needs still works under the whole profile: threads, a JIT's executable pages, a
/// shared frame, `no_new_privs`.
#[test]
fn the_engine_can_still_work() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&[]).unwrap();
    for k in [
        "thread",
        "exec_map",
        "socketpair_fd_pass",
        "seqpacket_socket",
        "no_new_privs",
    ] {
        assert_eq!(get(&r, k), "ok", "{k}: {r:?}");
    }
}

/// The scopes of Landlock ABI 6: an abstract unix socket and the host process cannot be reached.
#[test]
fn abstract_sockets_and_the_hosts_signals_are_out_of_reach() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    // The control: no layer. (seccomp alone closes `connect` too, so it cannot be the control.)
    let r = fx.run(&["--no-landlock", "--no-seccomp"]).unwrap();
    assert_eq!(get(&r, "abstract_connect"), "ok");
    assert_eq!(get(&r, "signal_parent"), "ok");
    // Landlock alone: the scopes are what stop them.
    let r = fx.run(&["--no-seccomp"]).unwrap();
    assert_eq!(get(&r, "abstract_connect"), "EPERM", "{r:?}");
    assert_eq!(get(&r, "signal_parent"), "EPERM");
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "abstract_connect"), "EPERM", "{r:?}");
    assert_eq!(get(&r, "signal_parent"), "EPERM");
}

// --- the profile refuses ------------------------------------------------------------------------

/// A layer that fails is a refusal: the canary does not run, and nothing is printed as if it had.
#[test]
fn enter_current_process_refuses_when_a_layer_fails() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&["--fail-landlock"]).unwrap_err();
    assert_eq!(r.code, Some(125), "{r:?}");
    assert!(r.stdout.is_empty(), "{r:?}");
    assert!(r.stderr.contains("Landlock"), "{r:?}");
    let r = fx.run(&["--fail-seccomp"]).unwrap_err();
    assert_eq!(r.code, Some(125), "{r:?}");
    assert!(r.stdout.is_empty(), "{r:?}");
    assert!(r.stderr.contains("seccomp"), "{r:?}");
    assert!(
        r.stderr.contains("partly confined"),
        "a failure after the first layer says so: {r:?}"
    );
    // And the same run without the fault enters.
    assert!(fx.run(&[]).is_ok());
}

/// A writable place that is not what the profile says is a refusal, before anything is applied.
#[test]
fn a_writable_place_that_is_too_much_is_refused() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    for bad in ["/tmp", "/", "/usr/lib"] {
        let out = fx.command().args(["--ipc", bad]).output().unwrap();
        // `--ipc` was given twice: the later wins.
        assert_eq!(out.status.code(), Some(125), "{bad}");
        assert!(out.stdout.is_empty(), "{bad}");
    }
    // not ours / writable by others
    let open = fx.p("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
    let out = fx.command().arg("--ipc").arg(&open).output().unwrap();
    assert_eq!(out.status.code(), Some(125));
}

// --- what the host reads --------------------------------------------------------------------------

/// `probe_engine` is `Full` only when every layer held on the canary, and names what did not.
#[test]
fn the_probe_says_full_only_when_every_layer_holds() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let full = Sandbox::probe_engine(&fx.profile());
    assert!(full.is_full(), "{full}");
    // A layer taken away is named, and the answer is not Full.
    for (guard, word) in [(Guard::Landlock, "Landlock"), (Guard::Seccomp, "seccomp")] {
        let got = Sandbox::probe_engine(&fx.profile().without(guard));
        let Isolation::Partial(missing) = &got else {
            panic!("expected Partial without {word}: {got}");
        };
        assert!(
            missing.iter().any(|m| m.starts_with(word)),
            "{word} is not named: {missing:?}"
        );
    }
    // `connect` allowed is the host's choice, and it is said.
    let open = Sandbox::probe_engine(&fx.profile().with_unix_connect(UnixConnect::Anywhere));
    let Isolation::Partial(missing) = &open else {
        panic!("expected Partial: {open}");
    };
    assert!(
        missing.iter().any(|m| m.contains("unix path sockets")),
        "{missing:?}"
    );
    // No helper: not tried, not Full.
    let none = Sandbox::probe_engine(&fx.profile().with_helper("/nonexistent/adam-sandbox-exec"));
    assert!(matches!(none, Isolation::None(_)), "{none}");
    // No private files left behind in the directory the probe worked beside.
    let left: Vec<_> = std::fs::read_dir(fx.base.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("engine-probe"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
