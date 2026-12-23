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
use std::os::unix::net::{SocketAddr, UnixDatagram, UnixListener};
use std::path::PathBuf;
use std::process::Command;

use adam_confine::sandbox::Guard;
use adam_confine::{EngineLayer, EngineProfile, Sandbox, UnixConnect};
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
    dgram: UnixDatagram,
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
        // A datagram socket a host leaves where the user's permissions reach it (journald, /dev/log).
        let dgram = UnixDatagram::bind(base.path().join("foreign/dgram")).unwrap();
        dgram.set_nonblocking(true).unwrap();
        Self {
            base,
            tcp,
            _abstract: abstract_listener,
            abstract_name,
            _foreign: foreign,
            dgram,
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
            .arg("--foreign-dgram")
            .arg(self.p("foreign/dgram"))
            .env_clear();
        c
    }

    /// The report of the canary run with `flags`, or the refusal.
    fn run(&self, flags: &[&str]) -> Result<BTreeMap<String, String>, Refused> {
        let out = run_with_timeout(self.command().args(flags));
        if !out.status.success() {
            return Err(Refused {
                code: out.status.code(),
                signal: std::os::unix::process::ExitStatusExt::signal(&out.status),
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

    /// Whether the datagram socket the engine must not reach received anything.
    fn dgram_was_reached(&self) -> bool {
        let mut b = [0u8; 8];
        self.dgram.recv(&mut b).is_ok()
    }

    fn profile(&self) -> EngineProfile {
        EngineProfile::new(self.p("ipc"))
            .with_private_tmp(self.p("tmp"))
            .with_helper(HELPER)
    }
}

/// A canary that waits for anything is a failed test, never a held slot: it is ended after a minute.
fn run_with_timeout(cmd: &mut Command) -> std::process::Output {
    use std::io::Read;
    use std::process::Stdio;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut text = Vec::new();
            let _ = pipe.read_to_end(&mut text);
            text
        })
    };
    let out = read(Box::new(child.stdout.take().unwrap()));
    let err = read(Box::new(child.stderr.take().unwrap()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the engine check did not end in 60 seconds"
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    // The pipes end with the check, and with it the processes it made (they die with it).
    std::process::Output {
        status,
        stdout: out.join().unwrap(),
        stderr: err.join().unwrap(),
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
    signal: Option<i32>,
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
    // (Landlock refuses a process outside its domain too, so the ptrace control has neither layer.)
    let r = fx.run(&["--no-landlock", "--no-seccomp"]).unwrap();
    assert_eq!(
        get(&r, "ptrace"),
        "ok",
        "the control must be able to ptrace"
    );
    let r = fx.run(&["--no-seccomp"]).unwrap();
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

/// A layer that fails is a refusal: the canary does not run, and nothing is printed as if it had. A
/// failure after the first layer is on ends the process: it never returns half confined.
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
    assert!(r.stderr.contains("nothing was applied"), "{r:?}");
    // Landlock is on and seccomp fails: the process is aborted, with nothing printed as a result.
    let r = fx.run(&["--fail-seccomp"]).unwrap_err();
    assert_eq!(r.signal, Some(6), "the process must abort: {r:?}");
    assert!(r.stdout.is_empty(), "{r:?}");
    assert!(r.stderr.contains("partly confined"), "{r:?}");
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
        let out = run_with_timeout(fx.command().args(["--ipc", bad]));
        // `--ipc` was given twice: the later wins.
        assert_eq!(out.status.code(), Some(125), "{bad}");
        assert!(out.stdout.is_empty(), "{bad}");
    }
    // not ours / writable by others
    let open = fx.p("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
    let out = run_with_timeout(fx.command().arg("--ipc").arg(&open));
    assert_eq!(out.status.code(), Some(125));
}

// --- what the host reads --------------------------------------------------------------------------

/// `probe_engine` gives a verdict for each layer, with no text to match; `Full` only when every
/// layer held and the host's namespace closes what the profile cannot.
#[test]
fn the_probe_says_full_only_when_every_layer_holds() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let probe = Sandbox::probe_engine(&fx.profile());
    assert!(probe.layers_hold(), "{:?}", probe.failed);
    assert!(probe.isolation(false).is_full());
    // A layer taken away is named by its layer, and the answer is not Full.
    for (guard, layer) in [
        (Guard::Landlock, EngineLayer::Landlock),
        (Guard::Seccomp, EngineLayer::Seccomp),
    ] {
        let probe = Sandbox::probe_engine(&fx.profile().without(guard));
        assert!(!probe.layers_hold());
        assert!(probe.failed_layers().contains(&layer), "{:?}", probe.failed);
        assert!(!probe.isolation(true).is_full());
    }
    // `connect` allowed is the host's choice: Partial until the host says its namespace closes it.
    let open = Sandbox::probe_engine(&fx.profile().with_unix_connect(UnixConnect::Anywhere));
    assert!(open.layers_hold(), "{:?}", open.failed);
    assert!(open.path_connect_open);
    assert!(matches!(open.isolation(false), Isolation::Partial(_)));
    assert!(open.isolation(true).is_full());
    // No helper: not tried, not Full.
    let none = Sandbox::probe_engine(&fx.profile().with_helper("/nonexistent/adam-sandbox-exec"));
    assert!(none.not_tried.is_some());
    assert!(matches!(none.isolation(true), Isolation::None(_)));
    // No private files left behind in the directory the probe worked beside.
    let left: Vec<_> = std::fs::read_dir(fx.base.path())
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("engine-probe"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// Mode, owner and entries of a folder.
fn state(dir: &std::path::Path) -> (u32, u32, u32, Vec<std::ffi::OsString>) {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(dir).unwrap();
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    (m.mode(), m.uid(), m.gid(), names)
}

/// The probe works in a folder of its own beside the IPC directory, and leaves the folder that holds both as it found
/// it. One that others can rename in (writable, not sticky) is not probed beside, and not changed either.
#[test]
fn the_probe_does_not_change_the_folder_that_holds_the_ipc_directory() {
    use std::os::unix::fs::PermissionsExt;
    if !capable() {
        return;
    }
    let base = tempfile::tempdir().unwrap();
    for (mode, probed) in [
        (0o755, true),
        (0o1777, true),
        (0o775, false),
        (0o777, false),
    ] {
        let parent = base.path().join(format!("host-{mode:o}"));
        let ipc = parent.join("ipc");
        std::fs::create_dir_all(&ipc).unwrap();
        std::fs::write(parent.join("kept"), "x").unwrap();
        std::fs::set_permissions(&ipc, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(mode)).unwrap();
        let before = state(&parent);
        let probe = Sandbox::probe_engine(&EngineProfile::new(&ipc).with_helper(HELPER));
        assert_eq!(state(&parent), before, "{mode:o}");
        if probed {
            assert!(probe.not_tried.is_none(), "{mode:o}: {:?}", probe.not_tried);
            assert!(probe.layers_hold(), "{mode:o}: {:?}", probe.failed);
        } else {
            let why = probe.not_tried.as_deref().unwrap_or_default();
            assert!(why.contains("can be written by others"), "{mode:o}: {why}");
        }
    }
}

// --- the second review's findings (each ran against the head before it was fixed) ------------------

/// The type of an `AF_UNIX` socket is an allow-list: `SOCK_RAW` is a datagram socket in the kernel.
#[test]
fn only_stream_and_seqpacket_unix_sockets_can_be_made() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    // The control: no seccomp. A raw unix socket reaches the datagram listener by path.
    let r = fx.run(&["--no-seccomp"]).unwrap();
    assert_eq!(get(&r, "unix_raw"), "ok");
    assert_eq!(get(&r, "unix_raw_sendto"), "ok", "{r:?}");
    assert!(
        fx.dgram_was_reached(),
        "the control did not reach the datagram socket"
    );
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "unix_raw"), "EPERM", "{r:?}");
    assert_eq!(get(&r, "unix_raw_sendto"), "no socket");
    assert_eq!(get(&r, "dgram_socket"), "EPERM");
    assert_eq!(get(&r, "seqpacket_socket"), "ok");
    assert!(
        !fx.dgram_was_reached(),
        "the engine reached a datagram socket"
    );
}

/// No metadata change outside the writable grants: Landlock does not govern it.
#[test]
fn the_metadata_of_a_file_outside_the_grants_cannot_change() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&["--no-seccomp"]).unwrap();
    for k in ["chmod_outside", "chown_outside", "utimes_outside"] {
        assert_eq!(get(&r, k), "ok", "the control must be able to {k}: {r:?}");
    }
    assert_ne!(get(&r, "setxattr_outside"), "EPERM");
    let r = fx.run(&[]).unwrap();
    for k in [
        "chmod_outside",
        "chown_outside",
        "utimes_outside",
        "setxattr_outside",
    ] {
        assert_eq!(get(&r, k), "EPERM", "{k}: {r:?}");
    }
}

/// Neither inotify nor the other processes' priority, CPU or I/O class: a hostile page must not watch
/// the user's files or freeze the desktop.
#[test]
fn the_engine_cannot_watch_files_or_renice_other_processes() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&["--no-seccomp"]).unwrap();
    for k in [
        "inotify_init",
        "setpriority_other",
        "ioprio_other",
        "affinity_other",
        "sched_other",
    ] {
        assert_eq!(get(&r, k), "ok", "the control must be able to {k}: {r:?}");
    }
    let r = fx.run(&[]).unwrap();
    for k in [
        "inotify_init",
        "setpriority_other",
        "ioprio_other",
        "affinity_other",
        "sched_other",
    ] {
        assert_eq!(get(&r, k), "EPERM", "{k}: {r:?}");
    }
    // Its own process: allowed.
    assert_eq!(get(&r, "setpriority_self"), "ok");
}

/// A content process makes threads only: no fork, no exec, no session of its own.
#[test]
fn the_engine_makes_threads_and_nothing_else() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&["--no-seccomp"]).unwrap();
    assert_eq!(get(&r, "fork"), "ok");
    assert_eq!(get(&r, "exec"), "ENOENT", "{r:?}");
    assert_eq!(get(&r, "setsid"), "ok");
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "fork"), "EPERM", "{r:?}");
    assert_eq!(get(&r, "exec"), "EPERM");
    assert_eq!(get(&r, "setsid"), "EPERM");
    assert_eq!(get(&r, "thread"), "ok");
}

/// What is granted is what the spec says, no more (`/dev` is five devices, not a directory) and no
/// less (fonts, `/proc/sys`, the processor count, a socket in the private tmp).
#[test]
fn the_grants_are_exactly_the_listed_paths() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&["--no-landlock"]).unwrap();
    assert_eq!(
        get(&r, "dev_list"),
        "ok",
        "the control must be able to list /dev"
    );
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "dev_list"), "EACCES", "{r:?}");
    assert!(["EACCES", "absent"].contains(&get(&r, "dev_ptmx")), "{r:?}");
    assert_eq!(get(&r, "dev_null_write"), "ok");
    assert_eq!(get(&r, "dev_urandom"), "ok");
    for k in ["etc_fonts", "var_cache_fontconfig"] {
        assert!(["ok", "absent"].contains(&get(&r, k)), "{k}: {r:?}");
    }
    for k in ["proc_sys", "sys_cpu", "proc_meminfo", "tmp_socket"] {
        assert_eq!(get(&r, k), "ok", "{k}: {r:?}");
    }
}

/// A helper never outlives its parent, whatever it is stuck on: it must not hold a slot or a pipe.
#[test]
fn an_engine_check_ends_when_its_parent_is_killed() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let mut helper = fx.command();
    helper.arg("--stall");
    let line = {
        let program = helper.get_program().to_owned();
        let args: Vec<_> = helper.get_args().map(ToOwned::to_owned).collect();
        let mut text = std::ffi::OsString::from("exec 2>/dev/null; '");
        text.push(&program);
        text.push("'");
        for a in args {
            text.push(" '");
            text.push(a);
            text.push("'");
        }
        // The parent is a shell that starts the helper, says its pid and waits.
        text.push(" < /dev/null & echo $!; wait");
        text
    };
    let mut parent = Command::new("/bin/sh")
        .arg("-c")
        .arg(line)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut pid = String::new();
    std::io::BufRead::read_line(
        &mut std::io::BufReader::new(parent.stdout.take().unwrap()),
        &mut pid,
    )
    .unwrap();
    let pid: u32 = pid.trim().parse().unwrap();
    // The helper is up and stuck.
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());
    parent.kill().unwrap();
    parent.wait().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::path::Path::new(&format!("/proc/{pid}")).exists() {
        let state = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
        // a zombie is dead; init reaps it
        if state.contains(") Z") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the helper outlived its parent by 5 seconds"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

// --- the remediation review's findings ----------------------------------------------------------

/// The engine changes no metadata at all, through a descriptor of a read grant either: a read-only
/// open is enough to `fchmod` a file the user owns.
#[test]
fn the_engine_changes_no_metadata_even_through_a_descriptor() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    let r = fx.run(&["--no-seccomp"]).unwrap();
    assert_eq!(
        get(&r, "fchmod_rdonly"),
        "ok",
        "the control must be able to: {r:?}"
    );
    assert_ne!(get(&r, "fsetxattr_rdonly"), "EPERM");
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "fchmod_rdonly"), "EPERM", "{r:?}");
    assert_eq!(get(&r, "fsetxattr_rdonly"), "EPERM");
    assert_eq!(get(&r, "file_setattr"), "EPERM");
}

/// What was open before the call is closed, except what the host lists.
#[test]
fn descriptors_made_before_the_call_are_closed_except_the_ones_listed() {
    if !capable() {
        return;
    }
    let fx = Fx::new();
    // The control: the host lists them. They stay open, so the check can see an open one.
    let r = fx.run(&["--keep-leaked"]).unwrap();
    assert_eq!(get(&r, "leaked_fd_closed"), "open", "{r:?}");
    assert_eq!(get(&r, "inotify_fd_closed"), "open");
    assert_eq!(get(&r, "kept_fd_open"), "ok");
    let r = fx.run(&[]).unwrap();
    assert_eq!(get(&r, "leaked_fd_closed"), "ok", "{r:?}");
    assert_eq!(get(&r, "inotify_fd_closed"), "ok");
    assert_eq!(get(&r, "kept_fd_open"), "ok");
}

/// An AppImage runs from a read-only squashfs at `/tmp/.mount_XXXXXX`: nobody can write it, so the
/// engine's own directory must be a read grant there, while the same place on a filesystem that can be
/// written stays refused. (A user and mount namespace makes the read-only mount without privileges.)
#[test]
fn a_grant_on_a_read_only_filesystem_is_accepted_wherever_it_is() {
    if !capable() {
        return;
    }
    let probe = Command::new("/usr/bin/unshare")
        .args(["-Urm", "/bin/true"])
        .output();
    if !probe.is_ok_and(|o| o.status.success()) {
        assert!(
            !required(),
            "ADAM_TEST_REQUIRE_SANDBOX is set but there is no user namespace"
        );
        println!(
            "::warning title=engine test skipped::no user namespace to make a read-only mount"
        );
        return;
    }
    let fx = Fx::new();
    let dir = format!("/tmp/.mount_adamtest{}", rand_tag());
    let script = r#"set -e
mkdir -p "$D"
mount -t tmpfs tmpfs "$D"
mkdir "$D/lib"
chmod 755 "$D" "$D/lib"
if [ "$RO" = 1 ]; then mount -o remount,bind,ro "$D"; fi
exec "$@""#;
    let run = |ro: bool| {
        let canary = fx.command();
        let mut cmd = Command::new("/usr/bin/unshare");
        cmd.args(["-Urm", "/bin/sh", "-c", script, "sh"])
            .arg(canary.get_program())
            .args(canary.get_args())
            .arg("--ro")
            .arg(format!("{dir}/lib"))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("D", &dir)
            .env("RO", if ro { "1" } else { "0" });
        run_with_timeout(&mut cmd)
    };
    let read_only = run(true);
    let writable = run(false);
    let _ = std::fs::remove_dir(&dir);
    assert!(
        read_only.status.success(),
        "a read-only mount under /tmp was refused: {}",
        String::from_utf8_lossy(&read_only.stderr)
    );
    assert!(String::from_utf8_lossy(&read_only.stdout).contains("canary_read=EACCES"));
    assert_eq!(writable.status.code(), Some(125));
    assert!(
        String::from_utf8_lossy(&writable.stderr).contains("under /tmp"),
        "{}",
        String::from_utf8_lossy(&writable.stderr)
    );
}
