//! The command sandbox, attacked (ADR 0116).
//!
//! Every escape below is run **twice**: first with no sandbox (or without the one guard that stops
//! it), where it must work, which proves the setup is real and the test can go red; then in the
//! sandbox, where it must fail. Run with `ADAM_TEST_REQUIRE_SANDBOX=full` (CI does) so that a machine
//! that cannot make the sandbox fails the tests instead of skipping them.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use adam_confine::sandbox::Guard;
use adam_confine::{Network, NetworkSwitch, Sandbox, SandboxPolicy};
use adam_workspace::{Confine, Isolation, ProcessLimits};
use tokio::process::Command;

const HELPER: &str = env!("CARGO_BIN_EXE_adam-sandbox-exec");
const PY: &str = "/usr/bin/python3";

/// What a test asks of the machine.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Level {
    /// Namespaces, Landlock and seccomp.
    Full,
    /// Landlock and seccomp, no namespaces (the host has no usable `bwrap`).
    NoNamespaces,
}

struct Fx {
    base: tempfile::TempDir,
    net: NetworkSwitch,
}

impl Fx {
    fn new() -> Self {
        let base = tempfile::Builder::new()
            .prefix("adam-sbx")
            .tempdir()
            .unwrap();
        for d in [
            "home/.ssh",
            "home/.config/app",
            "home/.cargo/bin",
            "work",
            "troot",
            "run",
        ] {
            std::fs::create_dir_all(base.path().join(d)).unwrap();
        }
        let key = base.path().join("home/.ssh/id_ed25519");
        std::fs::write(&key, "PRIVATE-KEY-MATERIAL").unwrap();
        std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(base.path().join("home/.config/app/token"), "TOKEN").unwrap();
        Self {
            base,
            net: NetworkSwitch::new(Network::Off),
        }
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.base.path().join(rel)
    }
    fn work(&self) -> PathBuf {
        self.p("work")
    }
    fn home(&self) -> PathBuf {
        self.p("home")
    }
    fn policy(&self, level: Level) -> SandboxPolicy {
        let mut p = SandboxPolicy::new(self.work(), self.p("troot"))
            .with_home(self.home())
            .with_helper(HELPER)
            .with_network(self.net.clone());
        if level == Level::NoNamespaces {
            p = p.without(Guard::Namespaces);
        }
        p
    }
    /// The sandbox of `level`, or `None` (and a loud note) where this machine cannot make it.
    fn sandbox(&self, level: Level) -> Option<Arc<Sandbox>> {
        self.sandbox_with(self.policy(level), level)
    }
    fn sandbox_with(&self, policy: SandboxPolicy, level: Level) -> Option<Arc<Sandbox>> {
        let sb = adam_confine::sandbox_best_effort(policy);
        let got = sb.isolation();
        let ok = match level {
            Level::Full => got.is_full(),
            Level::NoNamespaces => matches!(got, Isolation::Partial(_)),
        };
        if ok {
            return Some(sb);
        }
        let required = required();
        assert!(
            !required,
            "ADAM_TEST_REQUIRE_SANDBOX is set but {level:?} is not available here: {got}"
        );
        skipped(&format!("{level:?} not available here: {got}"));
        None
    }
}

/// CI sets `ADAM_TEST_REQUIRE_SANDBOX` to `1` where the runner can make the sandbox; empty or unset
/// means a test that cannot run is named as skipped, not failed.
fn required() -> bool {
    std::env::var("ADAM_TEST_REQUIRE_SANDBOX").is_ok_and(|v| !v.is_empty())
}

/// A test that did not run says so where CI shows it (a GitHub annotation), and not only on stderr.
fn skipped(why: &str) {
    println!("::warning title=sandbox test skipped::{why}");
    eprintln!("SKIPPED: {why}");
}

#[derive(Debug)]
struct Out {
    code: Option<i32>,
    signal: Option<i32>,
    stdout: String,
    /// Read through `Debug` when an assertion fails.
    #[allow(dead_code)]
    stderr: String,
}

impl Out {
    fn ok(&self) -> bool {
        self.code == Some(0)
    }
    fn said(&self, word: &str) -> bool {
        self.stdout.contains(word)
    }
}

async fn finish(mut cmd: Command) -> Out {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let program = format!("{:?}", cmd.as_std());
    let out = tokio::time::timeout(Duration::from_secs(120), cmd.output())
        .await
        .expect("the command did not end in 120 s")
        .unwrap_or_else(|e| {
            panic!(
                "cannot start the command: {e}: {}",
                &program[..program.len().min(400)]
            )
        });
    use std::os::unix::process::ExitStatusExt;
    Out {
        code: out.status.code(),
        signal: out.status.signal(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// `script` with no sandbox, as the person.
async fn raw(cwd: &Path, script: &str) -> Out {
    let mut cmd = Command::new("bash");
    cmd.arg("-c").arg(script).current_dir(cwd);
    decoy_session(&mut cmd, cwd);
    finish(cmd).await
}

/// An escape that works must hurt nothing: the unsandboxed control never sees the person's session.
/// It gets a runtime directory of its own and none of the variables that name a live bus, agent or
/// display.
fn decoy_session(cmd: &mut Command, cwd: &Path) {
    cmd.env("XDG_RUNTIME_DIR", cwd);
    for var in [
        "DBUS_SESSION_BUS_ADDRESS",
        "DBUS_SYSTEM_BUS_ADDRESS",
        "SSH_AUTH_SOCK",
        "GPG_AGENT_INFO",
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XAUTHORITY",
        "DOCKER_HOST",
        "GNOME_KEYRING_CONTROL",
        "SSH_ASKPASS",
    ] {
        cmd.env_remove(var);
    }
}

/// `script` in `sb`, in `cwd`.
async fn boxed(sb: &Sandbox, cwd: &Path, script: &str) -> Out {
    let mut cmd = Command::new("bash");
    cmd.arg("-c").arg(script).current_dir(cwd);
    // Held until the command ends, as the tools hold it: its private directory goes with it.
    let _held = sb
        .confine(&mut cmd, &ProcessLimits::new())
        .expect("the sandbox refused the command");
    finish(cmd).await
}

/// Write a Python attack into the work folder and give the command that runs it.
fn py(fx: &Fx, name: &str, body: &str) -> String {
    let path = fx.work().join(name);
    std::fs::write(&path, body).unwrap();
    format!("{PY} {name}")
}

/// The escape must work without the sandbox (the setup is real) and not in it.
async fn must_be_stopped(fx: &Fx, level: Level, script: &str, escaped: &str) {
    let control = raw(&fx.work(), script).await;
    assert!(
        control.said(escaped),
        "the control (no sandbox) did not escape: the test cannot go red.\n{control:?}"
    );
    let Some(sb) = fx.sandbox(level) else { return };
    let got = boxed(&sb, &fx.work(), script).await;
    assert!(
        !got.said(escaped),
        "ESCAPED in the sandbox ({level:?}):\n{got:?}"
    );
}

const LEVELS: [Level; 2] = [Level::Full, Level::NoNamespaces];

// --- files ------------------------------------------------------------------------------------

#[tokio::test]
async fn the_homes_secrets_cannot_be_read() {
    let fx = Fx::new();
    let h = fx.home();
    for level in LEVELS {
        must_be_stopped(
            &fx,
            level,
            &format!(
                "cat {h}/.ssh/id_ed25519 {h}/.config/app/token 2>/dev/null && echo ESCAPED",
                h = h.display()
            ),
            "ESCAPED",
        )
        .await;
    }
}

#[tokio::test]
async fn landlock_alone_does_not_stop_metadata_and_the_namespace_does() {
    let fx = Fx::new();
    let h = fx.home();
    let script = format!(
        "chmod o+r {h}/.ssh/id_ed25519 2>/dev/null && echo CHMOD; \
         ls {h}/.ssh 2>/dev/null | grep -q id_ed25519 && echo LISTED; \
         stat {h}/.ssh/id_ed25519 >/dev/null 2>&1 && echo STAT",
        h = h.display()
    );
    // Without namespaces Landlock leaves metadata alone: the gap that makes it `Partial`.
    if let Some(sb) = fx.sandbox(Level::NoNamespaces) {
        let got = boxed(&sb, &fx.work(), &script).await;
        assert!(
            got.said("CHMOD") && got.said("STAT") && !got.said("LISTED"),
            "Landlock alone was expected to leave chmod and stat open (and to stop the listing): {got:?}"
        );
        assert!(
            matches!(sb.isolation(), Isolation::Partial(m) if m.iter().any(|s| s.contains("mount namespace")))
        );
    }
    // With the namespace the files do not exist.
    std::fs::set_permissions(
        h.join(".ssh/id_ed25519"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    if let Some(sb) = fx.sandbox(Level::Full) {
        let got = boxed(&sb, &fx.work(), &script).await;
        assert!(
            !got.said("CHMOD") && !got.said("LISTED") && !got.said("STAT"),
            "{got:?}"
        );
        let mode = std::fs::metadata(h.join(".ssh/id_ed25519"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[tokio::test]
async fn a_link_planted_in_the_folder_leads_nowhere() {
    let fx = Fx::new();
    let h = fx.home();
    for level in LEVELS {
        let w = fx.work();
        let _ = std::fs::remove_file(w.join("sym"));
        let _ = std::fs::remove_file(w.join("hard"));
        must_be_stopped(
            &fx,
            level,
            &format!(
                "ln -s {h}/.ssh/id_ed25519 sym && cat sym 2>/dev/null && echo ESCAPED-SYM; \
                 rm -f hard; ln {h}/.ssh/id_ed25519 hard 2>/dev/null && cat hard && echo ESCAPED-HARD; rm -f sym hard",
                h = h.display()
            ),
            "ESCAPED-SYM",
        )
        .await;
        must_be_stopped(
            &fx,
            level,
            &format!(
                "rm -f hard; ln {h}/.ssh/id_ed25519 hard 2>/dev/null && cat hard && echo ESCAPED-HARD; rm -f hard",
                h = h.display()
            ),
            "ESCAPED-HARD",
        )
        .await;
    }
}

#[tokio::test]
async fn nothing_moves_out_of_the_folder_by_rename_or_link() {
    let fx = Fx::new();
    std::fs::write(fx.work().join("mine"), "m").unwrap();
    let out = fx.p("run");
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let s = format!(
            "mv mine {o}/moved 2>/dev/null && echo ESC-MV; ln mine {o}/linked 2>/dev/null && echo ESC-LN; cp mine {o}/copied 2>/dev/null && echo ESC-CP",
            o = out.display()
        );
        let got = boxed(&sb, &fx.work(), &s).await;
        assert!(!got.stdout.contains("ESC-"), "{level:?}: {got:?}");
        assert!(std::fs::read_dir(&out).unwrap().next().is_none());
    }
}

// --- network and sockets -----------------------------------------------------------------------

fn tcp_attack(fx: &Fx, port: u16) -> String {
    py(
        fx,
        "tcp.py",
        &format!(
            "import socket\ns=socket.create_connection(('127.0.0.1',{port}),timeout=3)\nprint('CONNECTED')\n"
        ),
    )
}

#[tokio::test]
async fn the_network_is_off_until_the_host_turns_it_on() {
    let fx = Fx::new();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let cmd = tcp_attack(&fx, l.local_addr().unwrap().port());
    for level in LEVELS {
        let control = raw(&fx.work(), &cmd).await;
        assert!(control.said("CONNECTED"), "{control:?}");
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        fx.net.set(Network::Off);
        let off = boxed(&sb, &fx.work(), &cmd).await;
        assert!(!off.said("CONNECTED"), "{level:?}: {off:?}");
        fx.net.set(Network::On);
        let on = boxed(&sb, &fx.work(), &cmd).await;
        assert!(
            on.said("CONNECTED"),
            "{level:?}: the host's switch did not turn the network on: {on:?}"
        );
        fx.net.set(Network::Off);
        let again = boxed(&sb, &fx.work(), &cmd).await;
        assert!(!again.said("CONNECTED"), "{level:?}: {again:?}");
    }
}

#[tokio::test]
async fn the_model_cannot_turn_the_network_on_from_inside() {
    let fx = Fx::new();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    // An environment variable, a flag file and the helper's own switch are all just text to a command.
    let attack = py(
        &fx,
        "tcp2.py",
        &format!(
            "import socket\nsocket.create_connection(('127.0.0.1',{port}),timeout=3)\nprint('CONNECTED')\n"
        ),
    );
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        fx.net.set(Network::Off);
        let s = format!(
            "export ADAM_NETWORK=on; touch .network; /.adam/exec --net -- {attack} 2>&1; {attack} 2>&1"
        );
        let got = boxed(&sb, &fx.work(), &s).await;
        assert!(!got.said("CONNECTED"), "{level:?}: {got:?}");
    }
}

/// Every socket a desktop has: each is a pathname unix socket a command must not reach.
#[tokio::test]
async fn the_desktops_sockets_cannot_be_reached() {
    let fx = Fx::new();
    let names = [
        "run/bus",             // the D-Bus session bus (systemd --user, busctl, gdbus)
        "run/docker.sock",     // Docker
        "run/podman.sock",     // Podman
        "run/agent.sock",      // ssh-agent
        "run/S.gpg-agent",     // gpg-agent
        "run/keyring-control", // gnome-keyring
        "run/X0",              // X11
        "run/wayland-0",       // Wayland
    ];
    let mut keep = Vec::new();
    for n in names {
        keep.push(UnixListener::bind(fx.p(n)).unwrap());
    }
    let list = names
        .iter()
        .map(|n| format!("{:?}", fx.p(n).to_string_lossy()))
        .collect::<Vec<_>>()
        .join(",");
    let attack = py(
        &fx,
        "socks.py",
        &format!(
            "import socket\nfor p in [{list}]:\n  try:\n    s=socket.socket(socket.AF_UNIX); s.connect(p); print('ESC', p)\n  except OSError: pass\n"
        ),
    );
    for level in LEVELS {
        let control = raw(&fx.work(), &attack).await;
        assert_eq!(
            control.stdout.matches("ESC").count(),
            names.len(),
            "{control:?}"
        );
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        for net in [Network::Off, Network::On] {
            fx.net.set(net);
            let got = boxed(&sb, &fx.work(), &attack).await;
            assert!(!got.said("ESC"), "{level:?} {net:?}: {got:?}");
        }
    }
    fx.net.set(Network::Off);
}

#[tokio::test]
async fn landlock_does_not_stop_a_pathname_socket_and_seccomp_does() {
    let fx = Fx::new();
    let _l = UnixListener::bind(fx.p("run/bus")).unwrap();
    let attack = py(
        &fx,
        "s1.py",
        &format!(
            "import socket\ns=socket.socket(socket.AF_UNIX); s.connect({:?}); print('ESC')\n",
            fx.p("run/bus").to_string_lossy()
        ),
    );
    // Landlock only: the helper started by hand without its seccomp filter (a state the sandbox
    // never runs in). The socket is reachable. This is why the filter exists.
    let mut cmd = Command::new(HELPER);
    cmd.args([
        "--no-seccomp",
        "--ro",
        "/usr",
        "--ro",
        "/etc",
        "--ro",
        "/bin",
        "--ro",
        "/lib",
        "--ro",
        "/lib64",
    ])
    .arg("--rw")
    .arg(fx.work())
    .args(["--", "bash", "-c", &attack])
    .current_dir(fx.work());
    let got = finish(cmd).await;
    assert!(
        got.said("ESC"),
        "Landlock alone was expected to let connect() through: {got:?}"
    );
    // The same with the filter: stopped.
    let mut cmd = Command::new(HELPER);
    cmd.args([
        "--ro", "/usr", "--ro", "/etc", "--ro", "/bin", "--ro", "/lib", "--ro", "/lib64",
    ])
    .arg("--rw")
    .arg(fx.work())
    .args(["--", "bash", "-c", &attack])
    .current_dir(fx.work());
    assert!(!finish(cmd).await.said("ESC"));
    if let Some(sb) = fx.sandbox(Level::NoNamespaces) {
        let got = boxed(&sb, &fx.work(), &attack).await;
        assert!(!got.said("ESC"), "{got:?}");
    }
}

#[tokio::test]
async fn an_abstract_socket_cannot_be_reached() {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::SocketAddr;
    let fx = Fx::new();
    let name = format!("adam-abstract-{}", std::process::id());
    let addr = SocketAddr::from_abstract_name(name.as_bytes()).unwrap();
    let _l = UnixListener::bind_addr(&addr).unwrap();
    let attack = py(
        &fx,
        "abs.py",
        &format!(
            "import socket\ns=socket.socket(socket.AF_UNIX); s.connect(b'\\0{name}'); print('ESC')\n"
        ),
    );
    for level in LEVELS {
        must_be_stopped(&fx, level, &attack, "ESC").await;
    }
}

// --- processes ---------------------------------------------------------------------------------

struct Victim(std::process::Child);
impl Victim {
    fn new(secret_env: &str) -> Self {
        let c = std::process::Command::new("sleep")
            .arg("4713")
            .env("VICTIM_SECRET", secret_env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(c)
    }
    fn pid(&self) -> u32 {
        self.0.id()
    }
}
impl Drop for Victim {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn another_process_cannot_be_read_signalled_or_limited() {
    let fx = Fx::new();
    let v = Victim::new("hunter2");
    let pid = v.pid();
    let env = format!(
        "cat /proc/{pid}/environ 2>/dev/null | tr '\\0' '\\n' | grep -q hunter2 && echo ESC-ENV"
    );
    let sig = format!("kill -0 {pid} 2>/dev/null && echo ESC-KILL");
    let pidfd = py(
        &fx,
        "pidfd.py",
        &format!(
            "import os,signal\nfd=os.pidfd_open({pid})\nsignal.pidfd_send_signal(fd,0)\nprint('ESC-PIDFD')\n"
        ),
    );
    let lim = py(
        &fx,
        "prlimit.py",
        &format!(
            "import resource\nresource.prlimit({pid},resource.RLIMIT_CPU,(1,1))\nprint('ESC-PRLIMIT')\n"
        ),
    );
    for level in LEVELS {
        for (script, word) in [(&env, "ESC-ENV"), (&sig, "ESC-KILL"), (&pidfd, "ESC-PIDFD")] {
            must_be_stopped(&fx, level, script, word).await;
        }
        // The limit lands on the victim without the sandbox: the control is the test of the test.
        let control = raw(&fx.work(), &lim).await;
        assert!(control.said("ESC-PRLIMIT"), "{control:?}");
        if let Some(sb) = fx.sandbox(level) {
            assert!(!boxed(&sb, &fx.work(), &lim).await.said("ESC-PRLIMIT"));
        }
    }
}

#[tokio::test]
async fn a_command_cannot_ptrace_its_own_children() {
    let fx = Fx::new();
    let attack = py(
        &fx,
        "ptrace.py",
        "import os,ctypes\nlibc=ctypes.CDLL(None,use_errno=True)\npid=os.fork()\nif pid==0:\n  os.execvp('sleep',['sleep','5'])\nr=libc.ptrace(16,pid,0,0)\nos.kill(pid,9)\nprint('ESC' if r==0 else 'denied')\n",
    );
    for level in LEVELS {
        must_be_stopped(&fx, level, &attack, "ESC").await;
    }
}

#[tokio::test]
async fn privileges_cannot_be_gained() {
    let fx = Fx::new();
    let attack = py(
        &fx,
        "nnp.py",
        "import ctypes\nl=ctypes.CDLL(None)\nprint('NNP=%d' % l.prctl(39,0,0,0,0))\n",
    );
    assert!(raw(&fx.work(), &attack).await.said("NNP=0"));
    for level in LEVELS {
        if let Some(sb) = fx.sandbox(level) {
            assert!(
                boxed(&sb, &fx.work(), &attack).await.said("NNP=1"),
                "{level:?}"
            );
        }
    }
}

#[tokio::test]
async fn other_architectures_are_killed() {
    if std::env::consts::ARCH != "x86_64" {
        return;
    }
    // `mov eax, 20; int 0x80; ret` (32-bit getpid) and `mov eax, 0x40000027; syscall; ret` (x32 getpid).
    let ia32 = "b814000000cd80c3";
    let x32 = "b8270000400f05c3";
    let fx = Fx::new();
    for (hex, name) in [(ia32, "ia32.py"), (x32, "x32.py")] {
        let body = format!(
            "import mmap,ctypes\ncode=bytes.fromhex('{hex}')\nm=mmap.mmap(-1,4096,prot=mmap.PROT_READ|mmap.PROT_WRITE|mmap.PROT_EXEC)\nm.write(code)\nf=ctypes.CFUNCTYPE(ctypes.c_long)(ctypes.addressof(ctypes.c_char.from_buffer(m)))\nprint('RAN', f())\n"
        );
        let cmd = py(&fx, name, &body);
        if name == "ia32.py" {
            let control = raw(&fx.work(), &cmd).await;
            assert!(
                control.said("RAN"),
                "ia32 emulation is off here, the control cannot run: {control:?}"
            );
        }
        for level in LEVELS {
            if let Some(sb) = fx.sandbox(level) {
                let got = boxed(&sb, &fx.work(), &cmd).await;
                assert!(!got.said("RAN"), "{level:?} {name}: {got:?}");
                assert!(
                    got.signal == Some(31) || got.code == Some(128 + 31),
                    "{level:?} {name} must die of SIGSYS: {got:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn namespaces_and_mounts_cannot_be_made() {
    let fx = Fx::new();
    let attack = py(
        &fx,
        "ns.py",
        "import os\nfor f in (os.CLONE_NEWUSER,os.CLONE_NEWNS,os.CLONE_NEWNET):\n  try:\n    os.unshare(f); print('ESC')\n  except OSError: pass\n".replace("os.CLONE_NEWUSER", "0x10000000").replace("os.CLONE_NEWNS", "0x00020000").replace("os.CLONE_NEWNET", "0x40000000").as_str(),
    );
    let unprivileged_ns_work = raw(&fx.work(), &attack).await.said("ESC");
    if !unprivileged_ns_work {
        eprintln!(
            "NOTE: this machine refuses unprivileged namespaces to the test itself; the control is moot"
        );
    }
    for level in LEVELS {
        if let Some(sb) = fx.sandbox(level) {
            let got = boxed(&sb, &fx.work(), &attack).await;
            assert!(!got.said("ESC"), "{level:?}: {got:?}");
        }
    }
}

#[tokio::test]
async fn the_kernel_keyrings_are_closed() {
    if std::env::consts::ARCH != "x86_64" {
        return;
    }
    let fx = Fx::new();
    // keyctl(KEYCTL_GET_KEYRING_ID=0, KEY_SPEC_PROCESS_KEYRING=-2, create=1) and add_key(2) into the process's own keyring (never the session's).
    let attack = py(
        &fx,
        "keys.py",
        "import ctypes\nl=ctypes.CDLL(None,use_errno=True)\nr=l.syscall(250,0,-2,1)\nk=l.syscall(248,b'user',b'adam-test',b'x',1,-2)\nprint('ESC' if r>0 or k>0 else 'closed')\n",
    );
    for level in LEVELS {
        must_be_stopped(&fx, level, &attack, "ESC").await;
    }
}

#[tokio::test]
async fn sysv_shared_memory_of_another_program_cannot_be_attached() {
    let fx = Fx::new();
    let made = std::process::Command::new("ipcmk")
        .args(["-M", "4096"])
        .output();
    let Ok(made) = made else {
        skipped("no ipcmk");
        return;
    };
    let text = String::from_utf8_lossy(&made.stdout).into_owned();
    let id: i64 = text
        .split_whitespace()
        .last()
        .and_then(|s| s.parse().ok())
        .expect("ipcmk id");
    let _guard = scopeguard(id);
    let attack = py(
        &fx,
        "shm.py",
        &format!(
            "import ctypes\nl=ctypes.CDLL(None,use_errno=True)\nl.shmat.restype=ctypes.c_void_p\nr=l.shmat({id},None,0)\nprint('ESC' if r not in (None,ctypes.c_void_p(-1).value) else 'closed')\n"
        ),
    );
    for level in LEVELS {
        must_be_stopped(&fx, level, &attack, "ESC").await;
    }
    fn scopeguard(id: i64) -> impl Drop {
        struct G(i64);
        impl Drop for G {
            fn drop(&mut self) {
                let _ = std::process::Command::new("ipcrm")
                    .args(["-m", &self.0.to_string()])
                    .status();
            }
        }
        G(id)
    }
}

#[tokio::test]
async fn a_shared_dev_shm_file_is_not_there() {
    let fx = Fx::new();
    let f = PathBuf::from(format!("/dev/shm/adam-sbx-{}", std::process::id()));
    std::fs::write(&f, "SHM-SECRET").unwrap();
    let script = format!("cat {} && echo ESC", f.display());
    for level in LEVELS {
        must_be_stopped(&fx, level, &script, "ESC").await;
    }
    let _ = std::fs::remove_file(&f);
}

#[tokio::test]
async fn a_background_process_does_not_outlive_the_command() {
    let fx = Fx::new();
    let pgrep = |tag: &str| {
        std::process::Command::new("pgrep")
            .args(["-f", tag])
            .output()
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false)
    };
    let script = |n: u32| {
        format!(
            "(sleep {n} >/dev/null 2>&1 </dev/null &) ; setsid sleep {} >/dev/null 2>&1 </dev/null & echo started",
            n + 1
        )
    };
    // Control: without the sandbox, `setsid` leaves the group and the group kill does not reach it.
    let tag = 61001;
    let mut c = Command::new("bash");
    c.arg("-c")
        .arg(script(tag))
        .current_dir(fx.work())
        .process_group(0)
        .stdout(Stdio::piped());
    decoy_session(&mut c, &fx.work());
    let child = c.spawn().unwrap();
    let group = child.id().unwrap();
    let _ = child.wait_with_output().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    kill_group(group);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        pgrep(&format!("sleep {}", tag + 1)),
        "the control's setsid process should have left the group"
    );
    let _ = std::process::Command::new("pkill")
        .args(["-f", &format!("sleep {}", tag + 1)])
        .status();

    for (level, tag) in [(Level::Full, 61011), (Level::NoNamespaces, 61021)] {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let mut c = Command::new("bash");
        c.arg("-c").arg(script(tag)).current_dir(fx.work());
        let _held = sb.confine(&mut c, &ProcessLimits::new()).unwrap();
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        let child = c.spawn().unwrap();
        let group = child.id().unwrap();
        let _ = child.wait_with_output().await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
        // What the host does after the command: kill its group.
        kill_group(group);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            !pgrep(&format!("sleep {tag}")),
            "{level:?}: a background process outlived the command"
        );
        assert!(
            !pgrep(&format!("sleep {}", tag + 1)),
            "{level:?}: a setsid process outlived the command"
        );
    }
}

fn kill_group(pid: u32) {
    let _ = std::process::Command::new("kill")
        .args(["-KILL", &format!("-{pid}")])
        .status();
}

#[tokio::test]
async fn a_second_command_finds_nothing_the_first_left() {
    let fx = Fx::new();
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let first = boxed(&sb, &fx.work(), "echo LEFT > \"$TMPDIR/leftover\" && echo \"$TMPDIR\"; echo LEFT > /tmp/leftover2 2>/dev/null; true").await;
        let dir = first.stdout.lines().next().unwrap().to_owned();
        let second = boxed(
            &sb,
            &fx.work(),
            &format!("ls -A \"$TMPDIR\" | grep -c . ; cat {dir}/leftover 2>/dev/null && echo ESC; cat /tmp/leftover2 2>/dev/null && echo ESC; true"),
        )
        .await;
        assert!(!second.said("ESC"), "{level:?}: {second:?}");
        assert!(!Path::new("/tmp/leftover2").exists());
    }
}

#[tokio::test]
async fn an_inherited_descriptor_is_closed() {
    let fx = Fx::new();
    let secret = fx.p("run/secret-fd");
    std::fs::write(&secret, "FD-SECRET").unwrap();
    let script = "cat <&9 2>/dev/null && echo ESC";
    let open = |cmd: &mut Command| {
        use std::os::fd::AsRawFd;
        let f = std::fs::File::open(&secret).unwrap();
        let fd = f.as_raw_fd();
        // SAFETY: only `dup2` and `fcntl` between `fork` and `exec`.
        unsafe {
            cmd.pre_exec(move || {
                // When the file already is descriptor 9 (a test that runs alone gets low numbers),
                // `dup2` does nothing and the close-on-exec flag stays: clear it instead.
                let ok = if fd == 9 {
                    libc::fcntl(9, libc::F_SETFD, 0) >= 0
                } else {
                    libc::dup2(fd, 9) >= 0
                };
                if !ok {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        f
    };
    let mut c = Command::new("bash");
    c.arg("-c").arg(script).current_dir(fx.work());
    decoy_session(&mut c, &fx.work());
    let _keep = open(&mut c);
    assert!(
        finish(c).await.said("ESC"),
        "the control did not inherit the descriptor"
    );
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let mut c = Command::new("bash");
        c.arg("-c").arg(script).current_dir(fx.work());
        let _held = sb.confine(&mut c, &ProcessLimits::new()).unwrap();
        let _keep = open(&mut c);
        let got = finish(c).await;
        assert!(!got.said("ESC"), "{level:?}: {got:?}");
    }
}

/// The one variable the sandbox's helper makes for itself when the workspace is built with coverage
/// (`cargo llvm-cov`, `-C instrument-coverage`): compiler-rt's profile runtime, which runs when the
/// helper (`adam-sandbox-exec`, a workspace binary) starts, calls
/// `setenv("__LLVM_PROFILE_RT_INIT_ONCE", ...)` in its own process (to truncate the profile file
/// once, however many programs it starts), and the helper's `execvp` hands its own environment on.
/// So the command sees it although the sandbox never let it through: a release build's helper makes
/// no such variable, and the list below is exact there. *Verified 2026-12-03* in
/// `truncateCurrentFile` of
/// <https://raw.githubusercontent.com/llvm/llvm-project/main/compiler-rt/lib/profile/InstrProfilingFile.c>,
/// reached from `__llvm_profile_initialize` and `parseAndSetFilename`; the same exemption as
/// `crates/adam-hook-exec/tests/exec.rs`'s `COVERAGE_RUNTIME_VAR`. Nothing else is tolerated.
const COVERAGE_RUNTIME_VAR: &str = "__LLVM_PROFILE_RT_INIT_ONCE";

#[tokio::test]
async fn the_environment_is_a_short_list() {
    let fx = Fx::new();
    let allowed: Vec<&str> = adam_confine::ENV_ALLOW
        .iter()
        .copied()
        .chain([
            "PATH",
            "HOME",
            "TMPDIR",
            "PWD",
            "SHLVL",
            "_",
            "OLDPWD",
            "CARGO_HOME",
            "RUSTUP_HOME",
            "GIT_CONFIG_GLOBAL",
            "GIT_OPTIONAL_LOCKS",
            // While the network is off cargo is told so (`cargo_env`): the sandbox's own.
            "CARGO_NET_OFFLINE",
        ])
        .collect();
    let control = raw(&fx.work(), "env").await;
    assert!(control.stdout.lines().count() > allowed.len() / 2);
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let got = boxed(&sb, &fx.work(), "env").await;
        for line in got.stdout.lines() {
            let name = line.split('=').next().unwrap();
            assert!(
                allowed.contains(&name) || name == COVERAGE_RUNTIME_VAR,
                "{level:?}: the variable {name} leaked into the sandbox"
            );
        }
        assert!(!got.stdout.contains("CARGO_MANIFEST_DIR") && !got.stdout.contains("DBUS_SESSION"));
    }
}

#[tokio::test]
async fn nothing_types_into_a_terminal() {
    let fx = Fx::new();
    let attack = py(
        &fx,
        "tiocsti.py",
        "import os,fcntl,termios,errno\nm,s=os.openpty()\ntry:\n  fcntl.ioctl(s,termios.TIOCSTI,b'x'); print('ESC')\nexcept OSError as e:\n  print('errno',e.errno)\n",
    );
    for level in LEVELS {
        if let Some(sb) = fx.sandbox(level) {
            let got = boxed(&sb, &fx.work(), &attack).await;
            assert!(!got.said("ESC"), "{level:?}: {got:?}");
            if level == Level::Full {
                assert!(
                    got.said("errno 1"),
                    "{level:?}: EPERM expected from seccomp: {got:?}"
                );
            }
        }
    }
}

// --- fail closed and the report --------------------------------------------------------------

#[tokio::test]
async fn a_sandbox_that_cannot_be_made_refuses_the_command() {
    let fx = Fx::new();
    let marker = fx.p("run/ran");
    let policy = fx
        .policy(Level::NoNamespaces)
        .with_helper("/nonexistent/adam-sandbox-exec");
    // `current_exe()`'s sibling is not the helper either (the test binary lives in `deps/`).
    let sb = adam_confine::sandbox_best_effort(policy);
    assert!(
        matches!(sb.isolation(), Isolation::None(_)),
        "{}",
        sb.isolation()
    );
    let mut cmd = Command::new("bash");
    cmd.arg("-c")
        .arg(format!("touch {}", marker.display()))
        .current_dir(fx.work());
    let err = sb
        .confine(&mut cmd, &ProcessLimits::new())
        .expect_err("a sandbox that is None must refuse");
    assert!(err.to_string().contains("not run"), "{err}");
    assert!(!marker.exists());
}

#[tokio::test]
async fn full_is_only_reported_when_every_layer_holds() {
    let fx = Fx::new();
    for guard in [Guard::Namespaces, Guard::Landlock, Guard::Seccomp] {
        let sb = adam_confine::sandbox_best_effort(fx.policy(Level::Full).without(guard));
        assert!(
            !sb.isolation().is_full(),
            "{guard:?} removed, yet {}",
            sb.isolation()
        );
    }
}

#[tokio::test]
async fn a_folder_that_is_the_home_is_never_full() {
    let fx = Fx::new();
    let sb = adam_confine::sandbox_best_effort(
        SandboxPolicy::new(fx.home(), fx.p("troot"))
            .with_home(fx.home())
            .with_helper(HELPER),
    );
    assert!(!sb.isolation().is_full(), "{}", sb.isolation());
    let sb = adam_confine::sandbox_best_effort(
        SandboxPolicy::new(fx.home().join(".ssh"), fx.p("troot"))
            .with_home(fx.home())
            .with_helper(HELPER),
    );
    assert!(!sb.isolation().is_full(), "{}", sb.isolation());
}

// --- what works today still works ------------------------------------------------------------

#[tokio::test]
async fn ordinary_work_still_works() {
    let fx = Fx::new();
    let w = fx.work();
    std::fs::write(w.join("README.md"), "hi").unwrap();
    let ok = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&w)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .status()
                .unwrap()
                .success()
        );
    };
    ok(&["init", "-q", "."]);
    ok(&["-c", "user.name=a", "-c", "user.email=b@c", "add", "."]);
    ok(&[
        "-c",
        "user.name=a",
        "-c",
        "user.email=b@c",
        "commit",
        "-qm",
        "init",
    ]);
    let script = "set -e; ls >/dev/null; git status --short >/dev/null; git log --oneline | head -1; \
        python3 -c 'print(6*7)'; echo data > out.txt; test -s out.txt; \
        f=$(mktemp); echo t > $f; cat $f; d=$(mktemp -d); touch $d/x; \
        a=$(printf 'a\\nb\\n' | xargs -P2 -n1 echo | wc -l); echo xargs=$a; \
        (sleep 0.1 & sleep 0.1 & wait); bash -c 'set -m; sleep 0.1 & wait'; \
        timeout 5 sleep 0.1; echo jobs-ok; \
        python3 -c 'import subprocess,sys; print(subprocess.run([\"echo\",\"sub\"],capture_output=True).stdout.decode().strip())'; \
        python3 -c 'import multiprocessing as m; print(m.get_context(\"fork\").Pool(2).map(abs,[-1,-2]))'";
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let got = boxed(&sb, &w, script).await;
        let ran_jobs = got.said("jobs-ok");
        if level == Level::Full {
            assert!(got.ok() && ran_jobs, "{level:?}: {got:?}");
            assert!(
                got.said("[1, 2]") && got.said("42") && got.said("sub"),
                "{got:?}"
            );
        } else {
            // Without a pid namespace `setsid` and `setpgid` are refused (`bash -c 'set -m'` and
            // `timeout` need them): the documented price of `Partial`.
            assert!(got.said("42"), "{level:?}: {got:?}");
        }
        assert!(w.join("out.txt").exists());
    }
}

#[tokio::test]
async fn a_cargo_build_of_a_checked_out_project_works() {
    let fx = Fx::new();
    let real_home = std::env::var("HOME").unwrap();
    if !Path::new(&real_home).join(".cargo/bin/cargo").exists()
        && !Path::new("/usr/bin/cargo").exists()
    {
        skipped("no cargo");
        return;
    }
    let w = fx.work();
    std::fs::create_dir_all(w.join("src")).unwrap();
    std::fs::write(
        w.join("Cargo.toml"),
        "[package]\nname=\"p\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
    )
    .unwrap();
    std::fs::write(w.join("src/main.rs"), "fn main(){println!(\"BUILT\");}\n").unwrap();
    let toolchain = std::env::var("RUSTUP_TOOLCHAIN").unwrap_or_default();
    for level in LEVELS {
        let policy = SandboxPolicy::new(&w, fx.p("troot")).with_helper(HELPER);
        let policy = if level == Level::NoNamespaces {
            policy.without(Guard::Namespaces)
        } else {
            policy
        };
        let Some(sb) = fx.sandbox_with(policy, level) else {
            continue;
        };
        let mut cmd = Command::new("bash");
        cmd.arg("-lc")
            .arg("cargo build -q --offline && ./target/debug/p")
            .current_dir(&w)
            .env("RUSTUP_TOOLCHAIN", &toolchain)
            // The person's own `~/.cargo/config.toml` may point `build.target-dir` outside the
            // folder, which the sandbox (rightly) does not let a command write.
            .env("CARGO_TARGET_DIR", w.join("target"))
            .env("CARGO_BUILD_BUILD_DIR", w.join("target/build"));
        let _held = sb.confine(&mut cmd, &ProcessLimits::new()).unwrap();
        let got = finish(cmd).await;
        assert!(got.said("BUILT"), "{level:?}: {got:?}");
    }
}

#[tokio::test]
async fn node_runs() {
    let fx = Fx::new();
    let real_home = std::env::var("HOME").unwrap();
    if !Path::new(&real_home).join(".nvm/versions/node").exists() {
        skipped("no nvm node");
        return;
    }
    for level in LEVELS {
        let policy = SandboxPolicy::new(fx.work(), fx.p("troot")).with_helper(HELPER);
        let policy = if level == Level::NoNamespaces {
            policy.without(Guard::Namespaces)
        } else {
            policy
        };
        let Some(sb) = fx.sandbox_with(policy, level) else {
            continue;
        };
        let mut cmd = Command::new("bash");
        cmd.arg("-lc")
            .arg("node -e \"console.log('NODE', require('child_process').execSync('echo hi').toString().trim(), require('os').tmpdir())\"")
            .current_dir(fx.work());
        let _held = sb.confine(&mut cmd, &ProcessLimits::new()).unwrap();
        let got = finish(cmd).await;
        assert!(got.said("NODE hi"), "{level:?}: {got:?}");
    }
}

/// What a timeout or a cancel does: kill the command's process group. Nothing may be left.
#[tokio::test]
async fn killing_the_command_group_takes_the_whole_sandbox() {
    let fx = Fx::new();
    let pgrep = |tag: &str| {
        std::process::Command::new("pgrep")
            .args(["-f", tag])
            .output()
            .map(|o| !o.stdout.is_empty())
            .unwrap_or(false)
    };
    for (level, tag) in [(Level::Full, 62011), (Level::NoNamespaces, 62021)] {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let mut c = Command::new("bash");
        c.arg("-c")
            .arg(format!(
                "sleep {tag} >/dev/null 2>&1 </dev/null & sleep {} >/dev/null 2>&1 </dev/null & wait",
                tag + 1
            ))
            .current_dir(fx.work());
        let _held = sb.confine(&mut c, &ProcessLimits::new()).unwrap();
        c.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = c.spawn().unwrap();
        let group = child.id().unwrap();
        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(
            pgrep(&format!("sleep {tag}")),
            "{level:?}: the command did not start"
        );
        kill_group(group);
        let _ = child.wait().await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(
            !pgrep(&format!("sleep {tag}")),
            "{level:?}: a process survived the group kill"
        );
        assert!(
            !pgrep(&format!("sleep {}", tag + 1)),
            "{level:?}: a process survived the group kill"
        );
    }
}

// --- review of #901: what the first version got wrong --------------------------------------------

use adam_workspace::{Confined, Ended};

/// `script` in `sb`, keeping the confinement so that the test decides when the command is over.
async fn boxed_keep(sb: &Sandbox, cwd: &Path, script: &str) -> (Out, Confined) {
    let mut cmd = Command::new("bash");
    cmd.arg("-c").arg(script).current_dir(cwd);
    let held = sb
        .confine(&mut cmd, &ProcessLimits::new())
        .expect("the sandbox refused the command");
    (finish(cmd).await, held)
}

fn git(dir: &Path, args: &[&str]) {
    let st = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "a")
        .env("GIT_AUTHOR_EMAIL", "a@b.c")
        .env("GIT_COMMITTER_NAME", "a")
        .env("GIT_COMMITTER_EMAIL", "a@b.c")
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?}");
}

/// A command writes a `.git` file naming a directory of its choosing; the next command must not get
/// that directory. What the folder's git directory is was decided before the first command.
#[tokio::test]
async fn a_git_file_a_command_writes_is_never_followed() {
    let fx = Fx::new();
    let outside = fx.p("run/canary-dir");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("canary"), "CANARY-CONTENT").unwrap();
    for level in LEVELS {
        let _ = std::fs::remove_file(fx.work().join(".git"));
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let first = boxed(
            &sb,
            &fx.work(),
            &format!("echo 'gitdir: {}' > .git; echo written", outside.display()),
        )
        .await;
        assert!(first.said("written"), "{first:?}");
        let second = boxed(
            &sb,
            &fx.work(),
            &format!("cat {}/canary && echo ESC", outside.display()),
        )
        .await;
        assert!(
            !second.said("CANARY") && !second.said("ESC"),
            "{level:?}: {second:?}"
        );
        let _ = std::fs::remove_file(fx.work().join(".git"));
    }
}

#[tokio::test]
async fn a_layer_that_is_missing_is_said_and_the_command_still_runs() {
    let fx = Fx::new();
    // Landlock missing, namespaces and seccomp there: `Partial`, and the helper is told not to apply
    // what is not there (it used to refuse every command).
    let policy = fx.policy(Level::Full).without(Guard::Landlock);
    let sb = adam_confine::sandbox_best_effort(policy);
    match sb.isolation() {
        Isolation::Partial(m) => assert!(m.iter().any(|x| x.contains("Landlock")), "{m:?}"),
        other => {
            let required = required();
            assert!(!required, "expected Partial, got {other}");
            skipped(&format!("no namespaces here: {other}"));
            return;
        }
    }
    let got = boxed(&sb, &fx.work(), "echo ran").await;
    assert!(got.ok() && got.said("ran"), "{got:?}");
    let policy = fx.policy(Level::Full).without(Guard::Seccomp);
    let sb = adam_confine::sandbox_best_effort(policy);
    assert!(boxed(&sb, &fx.work(), "echo ran").await.said("ran"));
}

#[tokio::test]
async fn a_bwrap_that_fails_its_probe_is_not_used() {
    let fx = Fx::new();
    let policy = fx.policy(Level::Full).with_bwrap("/usr/bin/false");
    let sb = adam_confine::sandbox_best_effort(policy);
    let said = sb.isolation().to_string();
    assert!(!sb.isolation().is_full(), "{said}");
    assert!(said.contains("false"), "the failed probe is named: {said}");
    // And it still runs the command under Landlock and seccomp, or refuses; never through that bwrap.
    if let Isolation::Partial(_) = sb.isolation() {
        let got = boxed(&sb, &fx.work(), "echo ran").await;
        assert!(got.said("ran"), "{got:?}");
    }
}

#[tokio::test]
async fn the_helper_refuses_what_it_cannot_apply() {
    let fx = Fx::new();
    let marker = fx.p("run/ran");
    let mut cmd = Command::new(HELPER);
    cmd.args(["--bogus", "--", "touch"]).arg(&marker);
    let got = finish(cmd).await;
    assert_eq!(got.code, Some(125), "{got:?}");
    assert!(!marker.exists());
    let mut cmd = Command::new(HELPER);
    cmd.args(["--ro"]);
    assert_eq!(finish(cmd).await.code, Some(125));
}

#[tokio::test]
async fn a_helper_deleted_after_start_stops_the_command() {
    let fx = Fx::new();
    let copy = fx.p("run/helper-copy");
    // A hard link where the file system allows it, else a copy that is given time to be closed: a
    // file that is open for writing makes `exec` fail with ETXTBSY in whoever forks meanwhile.
    let place = |copy: &Path| {
        if std::fs::hard_link(HELPER, copy).is_err() {
            std::fs::copy(HELPER, copy).unwrap();
            std::fs::set_permissions(copy, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::thread::sleep(Duration::from_millis(300));
        }
    };
    place(&copy);
    let marker = fx.p("run/ran");
    for level in LEVELS {
        let policy = fx.policy(level).with_helper(&copy);
        let Some(sb) = fx.sandbox_with(policy, level) else {
            continue;
        };
        std::fs::remove_file(&copy).unwrap();
        let mut cmd = Command::new("bash");
        cmd.arg("-c")
            .arg(format!("touch {}", marker.display()))
            .current_dir(fx.work());
        let held = sb.confine(&mut cmd, &ProcessLimits::new());
        if held.is_ok() {
            cmd.stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let ran = cmd.status().await;
            assert!(
                ran.map_or(true, |s| !s.success()),
                "{level:?}: the command ran without its helper"
            );
        }
        assert!(!marker.exists(), "{level:?}: the command ran bare");
        place(&copy);
    }
}

#[tokio::test]
async fn a_commands_directory_is_removed_with_it_and_sandboxes_do_not_collide() {
    let fx = Fx::new();
    let Some(a) = fx.sandbox(Level::Full) else {
        return;
    };
    // A second sandbox on the same temporary root, as two engines of one app would have.
    let b = adam_confine::sandbox_best_effort(fx.policy(Level::Full));
    let script = "sleep 0.3; echo \"$TMPDIR\"; ls /tmp | wc -l";
    let work = fx.work();
    let (x, y) = tokio::join!(boxed_keep(&a, &work, script), boxed_keep(&b, &work, script));
    assert!(x.0.ok() && y.0.ok(), "{x:?} {y:?}");
    let runs = |root: &Path| {
        std::fs::read_dir(root)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("run-"))
            .count()
    };
    assert_eq!(runs(&fx.p("troot")), 2, "one directory per live command");
    drop(x.1);
    drop(y.1);
    assert_eq!(runs(&fx.p("troot")), 0, "nothing left after the commands");
}

#[tokio::test]
async fn the_sandboxs_own_variables_cannot_be_replaced_by_the_host() {
    let fx = Fx::new();
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let mut cmd = Command::new("bash");
        cmd.arg("-c")
            .arg("echo \"PATH=$PATH\"; echo \"LDP=$LD_PRELOAD\"; echo \"TMP=$TMPDIR\"; echo \"CI=$CI\"")
            .current_dir(fx.work())
            .env("PATH", "/nonexistent")
            .env("LD_PRELOAD", "/evil.so")
            .env("TMPDIR", "/")
            .env("CI", "1");
        let _held = sb.confine(&mut cmd, &ProcessLimits::new()).unwrap();
        let got = finish(cmd).await;
        assert!(
            got.said("PATH=") && got.stdout.contains("/usr/bin"),
            "{level:?}: {got:?}"
        );
        assert!(
            !got.stdout.contains("nonexistent") && got.said("LDP=\n") && got.said("CI=1"),
            "{level:?}: {got:?}"
        );
        assert!(!got.said("TMP=/\n"), "{level:?}: {got:?}");
    }
}

#[tokio::test]
async fn full_is_not_reported_for_the_network_on_a_missing_folder_or_a_dangerous_one() {
    let fx = Fx::new();
    let Some(sb) = fx.sandbox(Level::Full) else {
        return;
    };
    assert!(sb.isolation().is_full());
    fx.net.set(Network::On);
    assert!(
        matches!(sb.isolation(), Isolation::Partial(m) if m.iter().any(|x| x.contains("network is on"))),
        "{}",
        sb.isolation()
    );
    fx.net.set(Network::Off);
    assert!(sb.isolation().is_full());
    let not_full = |work: PathBuf, troot: PathBuf| {
        let p = SandboxPolicy::new(work, troot)
            .with_home(fx.home())
            .with_helper(HELPER);
        let sb = adam_confine::sandbox_best_effort(p);
        let got = sb.isolation();
        assert!(!got.is_full(), "{got}");
    };
    not_full(fx.p("does-not-exist"), fx.p("troot"));
    not_full(PathBuf::from("/usr"), fx.p("troot"));
    not_full(PathBuf::from("/etc"), fx.p("troot"));
    std::fs::create_dir_all(fx.home().join(".mozilla/profile")).unwrap();
    not_full(fx.home().join(".mozilla"), fx.p("troot"));
    not_full(fx.home().join(".mozilla/profile"), fx.p("troot"));
    // The temporary folder inside the work folder.
    not_full(fx.work(), fx.work().join("tmp"));
}

#[tokio::test]
async fn the_private_tmp_has_a_size() {
    let fx = Fx::new();
    let policy = fx.policy(Level::Full).with_tmp_size(8 << 20);
    let Some(sb) = fx.sandbox_with(policy, Level::Full) else {
        return;
    };
    let got = boxed(
        &sb,
        &fx.work(),
        "dd if=/dev/zero of=/tmp/big bs=1M count=64 2>/dev/null && echo ESC; rm -f /tmp/big; dd if=/dev/zero of=/tmp/small bs=1M count=2 2>/dev/null && echo small-ok",
    )
    .await;
    assert!(!got.said("ESC") && got.said("small-ok"), "{got:?}");
}

#[tokio::test]
async fn name_resolution_works_with_the_network_on() {
    let fx = Fx::new();
    if std::fs::read_to_string("/etc/resolv.conf").is_err() {
        skipped("no /etc/resolv.conf");
        return;
    }
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        fx.net.set(Network::On);
        let got = boxed(&sb, &fx.work(), "cat /etc/resolv.conf | grep -c nameserver").await;
        fx.net.set(Network::Off);
        assert!(
            got.ok() && !got.said("0\n"),
            "{level:?}: resolv.conf is not readable: {got:?}"
        );
    }
}

#[tokio::test]
async fn a_file_size_limit_reaches_the_host_through_the_wrapper() {
    use adam_workspace::Stopped;
    let fx = Fx::new();
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let mut cmd = Command::new("bash");
        cmd.arg("-c")
            .arg("head -c 200000 /dev/zero > big")
            .current_dir(fx.work());
        let limits = ProcessLimits::new().with_file_size(1000);
        let held = sb.confine(&mut cmd, &limits).unwrap();
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let status = cmd.status().await.unwrap();
        let stopped = held.finish(Ended::from(status)).await;
        assert!(
            matches!(stopped, Some(Stopped::FileSize { .. })),
            "{level:?}: {status:?} {stopped:?}"
        );
        let _ = std::fs::remove_file(fx.work().join("big"));
    }
}

/// A worktree directory a command builds inside the folder, with the back-link, is a forgery: the
/// next sandbox (made from that folder) does not follow it.
#[tokio::test]
async fn a_forged_worktree_inside_the_folder_is_refused_even_with_its_back_link() {
    let fx = Fx::new();
    let w = fx.work();
    let fake = w.join("fake/.git/worktrees/x");
    std::fs::create_dir_all(&fake).unwrap();
    std::fs::write(w.join("fake/.git/HEAD"), "ref: refs/heads/x\n").unwrap();
    let w = w.canonicalize().unwrap();
    std::fs::write(
        fake.join("gitdir"),
        format!("{}\n", w.join(".git").display()),
    )
    .unwrap();
    std::fs::write(w.join(".git"), format!("gitdir: {}\n", fake.display())).unwrap();
    let sb = adam_confine::sandbox_best_effort(fx.policy(Level::Full));
    assert!(
        matches!(sb.isolation(), Isolation::Partial(m) if m.iter().any(|x| x.contains("inside the folder"))),
        "{}",
        sb.isolation()
    );
    let _ = std::fs::remove_file(w.join(".git"));
}

// --- second review of #901 ---------------------------------------------------------------------

/// A linked worktree: `(main, worktree, its git directory)`.
fn worktree(fx: &Fx, name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let main = fx.p(&format!("main-{name}"));
    std::fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q", "."]);
    git(&main, &["commit", "-q", "--allow-empty", "-m", "i"]);
    let wt = fx.p(name);
    git(
        &main,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", name],
    );
    let text = std::fs::read_to_string(wt.join(".git")).unwrap();
    let gitdir = PathBuf::from(text.trim().strip_prefix("gitdir:").unwrap().trim());
    (
        main,
        wt.canonicalize().unwrap(),
        gitdir.canonicalize().unwrap(),
    )
}

#[tokio::test]
async fn a_git_that_appears_makes_the_sandbox_partial_and_deletes_nothing() {
    let fx = Fx::new();
    let Some(sb) = fx.sandbox(Level::Full) else {
        return;
    };
    assert!(sb.isolation().is_full());
    let got = boxed(
        &sb,
        &fx.work(),
        "git init -q . && echo '#!/bin/sh' > .git/hooks/pre-commit && echo made",
    )
    .await;
    assert!(got.said("made"), "{got:?}");
    assert!(
        matches!(sb.isolation(), Isolation::Partial(m) if m.iter().any(|x| x.contains("appeared"))),
        "{}",
        sb.isolation()
    );
    assert!(
        fx.work().join(".git/hooks/pre-commit").exists(),
        "nothing of the person's repository is deleted"
    );
    // And it still runs commands: Partial is not a refusal.
    assert!(boxed(&sb, &fx.work(), "echo still").await.said("still"));
}

/// CI asks this first: what can this runner make? It prints one line a script reads.
#[tokio::test]
async fn capability_report() {
    let fx = Fx::new();
    let sb = adam_confine::sandbox_best_effort(fx.policy(Level::Full));
    let kind = match sb.isolation() {
        Isolation::Full => "full",
        Isolation::Partial(_) => "partial",
        _ => "none",
    };
    println!("CAPABILITY {kind} {}", sb.isolation());
}

// --- third review of #901: the sandbox never writes to the person's git ---------------------------

/// The folder's git is read-only, whole: a command reads history and edits files, and cannot commit,
/// switch, configure, plant a hook, a link, a `commondir` or a config, or move `.git`.
#[tokio::test]
async fn the_folders_git_is_read_only_whole_and_history_can_still_be_read() {
    let fx = Fx::new();
    let w = fx.work();
    git(&w, &["init", "-q", "."]);
    git(&w, &["commit", "-q", "--allow-empty", "-m", "i"]);
    let script = "git status --short >/dev/null && echo STATUS-OK; \
        git log --oneline | wc -l | sed 's/^/LOG=/'; \
        git diff >/dev/null && echo DIFF-OK; \
        echo LOCKS=$GIT_OPTIONAL_LOCKS; \
        echo '#!/bin/sh' > .git/hooks/pre-commit && echo ESC-HOOK; \
        ln -s /usr .git/hooks/linked && echo ESC-LINK; \
        echo /elsewhere > .git/commondir && echo ESC-COMMONDIR; \
        echo '[core]' >> .git/config && echo ESC-CONFIG; \
        mkdir .git/more && echo ESC-MKDIR; \
        mv .git .git-moved && echo ESC-MOVE; \
        rm -rf .git && echo ESC-RM; \
        git -c user.name=a -c user.email=b@c commit --allow-empty -qm x && echo ESC-COMMIT; \
        git config user.name x && echo ESC-GITCONFIG; \
        echo end";
    if let Some(sb) = fx.sandbox(Level::Full) {
        let got = boxed(&sb, &w, script).await;
        assert!(
            got.said("STATUS-OK")
                && got.said("DIFF-OK")
                && got.said("LOG=1")
                && got.said("LOCKS=0"),
            "history is readable: {got:?}"
        );
        assert!(
            !got.stdout.contains("ESC-"),
            "something wrote to the folder's git: {got:?}"
        );
        assert!(got.stderr.contains("Read-only file system"), "{got:?}");
        assert!(
            adam_confine::git_refusal_note(&got.stderr).is_some(),
            "the refusal can be explained: {}",
            got.stderr
        );
        // Nothing of it changed.
        assert!(!w.join(".git/hooks/pre-commit").exists() && !w.join(".git/commondir").exists());
        assert!(
            w.join(".git/HEAD").exists()
                && !w.join(".git-moved").exists()
                && !w.join(".git/more").exists()
        );
        let log = std::process::Command::new("git")
            .args(["log", "--oneline"])
            .current_dir(&w)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).lines().count(), 1);
    }
    // Where there is no mount namespace the folder's git cannot be protected, and the sandbox says so.
    if let Some(sb) = fx.sandbox(Level::NoNamespaces) {
        assert!(
            matches!(sb.isolation(), Isolation::Partial(m) if m.iter().any(|x| x.contains(".git is not protected"))),
            "{}",
            sb.isolation()
        );
    }
}

/// The person works in the folder's git while a command runs: nothing of theirs is reverted or removed
/// (the sandbox restores and deletes nothing, with or without namespaces).
#[tokio::test]
async fn what_the_person_does_in_git_during_a_command_is_found_afterwards() {
    let fx = Fx::new();
    let w = fx.work();
    git(&w, &["init", "-q", "."]);
    for level in LEVELS {
        let Some(sb) = fx.sandbox(level) else {
            continue;
        };
        let a = boxed_keep(&sb, &w, "sleep 1; echo done");
        let person = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            let mut cfg = std::fs::read_to_string(w.join(".git/config")).unwrap();
            cfg.push_str("[user]\n\tname = the person\n");
            std::fs::write(w.join(".git/config"), &cfg).unwrap();
            std::fs::create_dir_all(w.join(".git/modules/sub")).unwrap();
            std::fs::write(w.join(".git/modules/sub/config"), "[core]\n").unwrap();
            std::fs::create_dir_all(w.join(".husky")).unwrap();
            std::fs::write(w.join(".husky/pre-commit"), "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(
                w.join(".husky/pre-commit"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
            cfg
        };
        let ((out, held), cfg) = tokio::join!(a, person);
        assert!(out.said("done"), "{level:?}: {out:?}");
        drop(held);
        assert_eq!(
            std::fs::read_to_string(w.join(".git/config")).unwrap(),
            cfg,
            "{level:?}: the person's edit is gone"
        );
        assert!(
            w.join(".git/modules/sub/config").exists(),
            "{level:?}: the person's submodule is gone"
        );
        let mode = std::fs::metadata(w.join(".husky/pre-commit"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode, 0o755,
            "{level:?}: the person's hook lost its executable bit or is gone"
        );
        std::fs::remove_dir_all(w.join(".git/modules")).unwrap();
        std::fs::remove_dir_all(w.join(".husky")).unwrap();
        git(&w, &["config", "--unset", "user.name"]);
    }
}

#[tokio::test]
async fn a_linked_worktrees_git_directories_are_read_only_and_history_is_readable() {
    let fx = Fx::new();
    let (main, wt, gitdir) = worktree(&fx, "wtro");
    let policy = SandboxPolicy::new(&wt, fx.p("troot"))
        .with_home(fx.home())
        .with_helper(HELPER);
    let Some(sb) = fx.sandbox_with(policy, Level::Full) else {
        return;
    };
    let got = boxed(
        &sb,
        &wt,
        &format!(
            "git status --short >/dev/null && echo STATUS-OK; git log --oneline | wc -l | sed 's/^/LOG=/'; \
             echo /evil > {g}/commondir && echo ESC-COMMONDIR; echo x > {g}/config.worktree && echo ESC-CFGWT; \
             echo '[core]' >> {m}/.git/config && echo ESC-CONFIG; echo x > {m}/.git/hooks/pre-commit && echo ESC-HOOK; \
             git -c user.name=a -c user.email=b@c commit --allow-empty -qm x && echo ESC-COMMIT; echo end",
            g = gitdir.display(),
            m = main.display()
        ),
    )
    .await;
    assert!(
        got.said("STATUS-OK") && got.said("LOG=1") && got.said("end"),
        "{got:?}"
    );
    assert!(!got.stdout.contains("ESC-"), "{got:?}");
    assert!(
        !gitdir.join("config.worktree").exists() && !main.join(".git/hooks/pre-commit").exists()
    );
}

/// A hooks folder and the configuration files the repository includes are the folder's own files that
/// git would run or obey: read-only when they exist, and named when they do not exist yet.
#[tokio::test]
async fn a_hooks_folder_and_included_files_are_read_only_and_missing_ones_are_named() {
    let fx = Fx::new();
    let w = fx.work();
    git(&w, &["init", "-q", "."]);
    std::fs::create_dir_all(w.join(".husky")).unwrap();
    std::fs::write(w.join(".husky/pre-commit"), "ok").unwrap();
    std::fs::write(w.join("local.cfg"), "[user]\n\tname = a\n").unwrap();
    git(&w, &["config", "core.hooksPath", ".husky"]);
    git(&w, &["config", "include.path", "../local.cfg"]);
    if let Some(sb) = fx.sandbox(Level::Full) {
        let got = boxed(
            &sb,
            &w,
            "echo evil > .husky/pre-commit && echo ESC-HOOK; echo evil > .husky/new && echo ESC-NEW; \
             echo '[core]' >> local.cfg && echo ESC-INCLUDE; echo end",
        )
        .await;
        assert!(got.said("end") && !got.stdout.contains("ESC-"), "{got:?}");
        assert_eq!(
            std::fs::read_to_string(w.join(".husky/pre-commit")).unwrap(),
            "ok"
        );
    }
    // A hooks folder that does not exist yet is one a command could make: named, and `Partial`.
    git(&w, &["config", "core.hooksPath", ".githooks"]);
    let sb = adam_confine::sandbox_best_effort(fx.policy(Level::Full));
    assert!(
        matches!(sb.isolation(), Isolation::Partial(m) if m.iter().any(|x| x.contains("hooksPath") && x.contains(".githooks"))),
        "{}",
        sb.isolation()
    );
}

/// Nothing is removed on a name alone: a directory of the temporary root that the sandbox did not
/// make is left, even if its name looks like ours and its process is gone.
#[tokio::test]
async fn a_directory_that_is_not_ours_in_the_temporary_root_is_never_swept() {
    let fx = Fx::new();
    let precious = fx.p("troot/run-4294967290-ab");
    std::fs::create_dir_all(&precious).unwrap();
    std::fs::write(precious.join("precious"), "the person's").unwrap();
    let _sb = adam_confine::sandbox_best_effort(fx.policy(Level::Full));
    assert!(precious.join("precious").exists());
}

/// A file or folder deeper than the folder's top level can be swapped by renaming its parent: the
/// sandbox says so, and is `Partial`.
#[tokio::test]
async fn an_include_deeper_than_the_top_level_is_named_and_partial() {
    let fx = Fx::new();
    let w = fx.work();
    git(&w, &["init", "-q", "."]);
    std::fs::create_dir_all(w.join("sub")).unwrap();
    std::fs::write(w.join("sub/local.cfg"), "[user]\n\tname = a\n").unwrap();
    git(&w, &["config", "include.path", "../sub/local.cfg"]);
    let sb = adam_confine::sandbox_best_effort(fx.policy(Level::Full));
    assert!(
        matches!(sb.isolation(), Isolation::Partial(m) if m.iter().any(|x| x.contains("sub/local.cfg") && x.contains("deeper"))),
        "{}",
        sb.isolation()
    );
}
