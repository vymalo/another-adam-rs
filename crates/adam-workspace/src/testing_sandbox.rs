//! A real git sandbox server for the tests of crates that use this one (feature `test-util`).
//!
//! [`GitSandboxServer`] starts the `adam-git-sandbox` binary as a process, on a socket in a directory
//! of the test, with the work volume `root`, and keeps its log. The binary is built on first use with
//! `cargo build -p adam-git-sandbox` in the target directory and the profile of the running test
//! binary (`CARGO_BIN_EXE_*` exists only in the package that owns a binary). The server runs with an
//! environment of its own (`PATH` and its three variables), so a program it runs sees the server's
//! surroundings and not the test's: that is the point of using a process.

use adam_cell::OnceCell;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// A variable of the server's own environment, with this value: what a program that runs in the
/// sandbox can read of the server, and that the test's own environment does not have.
pub const SANDBOX_MARKER: (&str, &str) = ("SANDBOX_SIDE", "the-sandboxs-own-variable");

/// One command the server ran, as its log says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RanCommand {
    /// The git subcommand.
    pub subcommand: String,
    /// The directory it ran in.
    pub cwd: PathBuf,
    /// How it ended: `exit 0`, `signal 9`, `refused: ...`.
    pub status: String,
}

/// The server as a process. Killed when dropped.
#[derive(Debug)]
pub struct GitSandboxServer {
    child: Child,
    socket: PathBuf,
    log: PathBuf,
}

/// The server's binary, built on first use.
///
/// # Panics
///
/// When cargo cannot build it (this is test support).
#[allow(clippy::expect_used)]
fn binary() -> &'static Path {
    static PATH: OnceCell<PathBuf> = OnceCell::const_new();
    adam_cell::get_or_init(&PATH, || {
        let exe = std::env::current_exe().expect("test executable path");
        // The nearest directory named after a built-in profile, wherever cargo put the test under
        // it (`<profile>/deps/<test>`, or deeper in a newer layout); else the old guess.
        let profile_dir = exe
            .ancestors()
            .skip(1)
            .find(|dir| {
                matches!(
                    dir.file_name().and_then(|n| n.to_str()),
                    Some("debug" | "release")
                )
            })
            .or_else(|| exe.parent().and_then(Path::parent))
            .expect("<target>/<profile>/deps/<test>")
            .to_path_buf();
        let profile = profile_dir
            .file_name()
            .and_then(|n| n.to_str())
            .expect("profile directory name")
            .to_owned();
        let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned());
        let mut cmd = Command::new(cargo);
        cmd.args([
            "build",
            "--quiet",
            "--locked",
            "-p",
            "adam-git-sandbox",
            "--bin",
            "adam-git-sandbox",
        ]);
        match profile.as_str() {
            "debug" => {}
            "release" => {
                cmd.arg("--release");
            }
            other => {
                cmd.args(["--profile", other]);
            }
        }
        // The same target directory as this test binary, wherever it is.
        cmd.env(
            "CARGO_TARGET_DIR",
            profile_dir.parent().expect("target dir"),
        );
        let status = cmd.status().expect("cargo runs");
        assert!(status.success(), "building adam-git-sandbox failed");
        let bin = profile_dir.join(format!("adam-git-sandbox{}", std::env::consts::EXE_SUFFIX));
        assert!(bin.is_file(), "{} was not built", bin.display());
        bin
    })
}

/// The address the server listens on for a test that works in `dir`: a socket file in it.
#[cfg(unix)]
fn socket_in(dir: &Path) -> PathBuf {
    dir.join("git.sock")
}

/// The address the server listens on for a test that works in `dir`: a named pipe. A pipe is not a
/// file of `dir`, and its name is global to the machine, so it carries the directory's own name (a
/// test's directory is unique) and the process id.
#[cfg(windows)]
fn socket_in(dir: &Path) -> PathBuf {
    let unique: String = dir
        .to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let unique = &unique[unique.len().saturating_sub(80)..];
    PathBuf::from(format!(
        r"\\.\pipe\adam-git-sandbox-test-{}-{unique}",
        std::process::id()
    ))
}

/// Whether a connection to `socket` is accepted.
#[cfg(unix)]
fn accepts(socket: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(socket).is_ok()
}

/// Whether a connection to `socket` is accepted. A pipe is opened as a file; a pipe whose instances
/// are all in use (`ERROR_PIPE_BUSY`) has a server on it, but it is not waited for here: the next
/// round asks again.
#[cfg(windows)]
fn accepts(socket: &Path) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(socket)
        .is_ok()
}

impl GitSandboxServer {
    /// Start a server whose socket and log are in `dir` and whose work volume is `root` (an
    /// existing directory), and wait until it accepts a connection.
    ///
    /// # Panics
    ///
    /// When it cannot be started (this is test support).
    #[allow(clippy::expect_used, clippy::unwrap_used)]
    pub fn start(dir: &Path, root: &Path) -> Self {
        let socket = socket_in(dir);
        let log = dir.join("git-sandbox.log");
        let mut server = Command::new(binary());
        server
            .env_clear()
            .env("PATH", std::env::var_os("PATH").expect("PATH is set"))
            .env("GIT_SANDBOX_LISTEN", &socket)
            .env("GIT_SANDBOX_ROOT", root)
            .env(SANDBOX_MARKER.0, SANDBOX_MARKER.1)
            .stdout(std::fs::File::create(&log).unwrap())
            .stderr(Stdio::null());
        // A Windows program without `SystemRoot` cannot use the system libraries it loads (sockets, the
        // certificate store): it is the one variable of the test's own environment the server keeps.
        #[cfg(windows)]
        if let Some(root) = std::env::var_os("SystemRoot") {
            server.env("SystemRoot", root);
        }
        let child = server.spawn().expect("the server starts");
        let deadline = Instant::now() + Duration::from_secs(20);
        // The socket file appears at `bind`, before `listen`: only a connect that is accepted
        // shows the server answers.
        while !accepts(&socket) {
            assert!(
                Instant::now() < deadline,
                "the sandbox did not listen within 20 s"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Self { child, socket, log }
    }

    /// The socket the server listens on.
    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// The server's process id: the ancestor a program it runs finds.
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    /// The text of the server's log.
    pub fn log(&self) -> String {
        std::fs::read_to_string(&self.log).unwrap_or_default()
    }

    /// Every command the server ran so far, in order. A command's line is written before the caller
    /// is told it has ended.
    pub fn commands(&self) -> Vec<RanCommand> {
        self.log()
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|line| line["fields"]["message"] == "git command")
            .map(|line| {
                let field = |name: &str| line["fields"][name].as_str().unwrap_or("").to_owned();
                RanCommand {
                    subcommand: field("subcommand"),
                    cwd: PathBuf::from(field("cwd")),
                    status: field("status"),
                }
            })
            .collect()
    }

    /// The git subcommand of every command the server ran so far, in order.
    pub fn subcommands(&self) -> Vec<String> {
        self.commands().into_iter().map(|c| c.subcommand).collect()
    }
}

impl Drop for GitSandboxServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
