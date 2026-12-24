//! Helpers shared by every group. A porter adds to this file only what a second job needs; one
//! job's own helper stays in that job's file.

// Porters use these helpers as they port; until a job uses one, it is unused.
#![allow(dead_code)]

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result, bail};

/// The repository root: `tools/xtask/../..`, fixed when xtask is built.
pub fn root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .expect("tools/xtask sits two levels below the repository root")
        .to_path_buf()
}

/// Reads a file of the repository (a path from the root).
pub fn read(rel: &str) -> Result<String> {
    let path = root().join(rel);
    std::fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))
}

/// Whether `tool` is an executable on `PATH`.
pub fn which(tool: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|dir| dir.join(tool).is_file())
}

/// The variables a child must not inherit. `cargo run` (the `cargo xtask` alias) and rustup's
/// proxy export them to xtask, and a nested `cargo` that inherits them ignores the toolchain the
/// directory it runs in asks for (`RUSTUP_TOOLCHAIN`) or sees xtask's own package (`CARGO_PKG_*`,
/// `CARGO_MANIFEST_DIR`, ...). `RUSTC_WRAPPER`, `CARGO_HOME` and `CARGO_TARGET_DIR` are the
/// machine's, so they stay.
pub fn is_leaked_var(name: &str) -> bool {
    matches!(
        name,
        "RUSTUP_TOOLCHAIN"
            | "CARGO"
            | "CARGO_MANIFEST_DIR"
            | "CARGO_MANIFEST_PATH"
            | "CARGO_BIN_NAME"
            | "CARGO_CRATE_NAME"
            | "CARGO_PRIMARY_PACKAGE"
    ) || name.starts_with("CARGO_PKG_")
        || name.starts_with("CARGO_BIN_EXE_")
}

fn quote(arg: &str) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./=:,@+%".contains(c));
    if plain {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// A command to run from the repository root. It echoes its line (`+ prog args`) before it runs.
pub struct Cmd {
    prog: String,
    args: Vec<String>,
    envs: Vec<(String, String)>,
    dir: Option<PathBuf>,
    clear_env: bool,
    stdin: Option<String>,
}

impl Cmd {
    pub fn new(prog: impl AsRef<OsStr>) -> Self {
        Self {
            prog: prog.as_ref().to_string_lossy().into_owned(),
            args: Vec::new(),
            envs: Vec::new(),
            dir: None,
            clear_env: false,
            stdin: None,
        }
    }

    pub fn arg(mut self, a: impl AsRef<OsStr>) -> Self {
        self.args.push(a.as_ref().to_string_lossy().into_owned());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        for a in args {
            self = self.arg(a);
        }
        self
    }

    pub fn env(mut self, k: &str, v: impl AsRef<OsStr>) -> Self {
        self.envs
            .push((k.to_string(), v.as_ref().to_string_lossy().into_owned()));
        self
    }

    /// Runs in `dir`, relative to the repository root.
    pub fn dir(mut self, dir: impl AsRef<Path>) -> Self {
        self.dir = Some(dir.as_ref().to_path_buf());
        self
    }

    /// Starts the child with an empty environment, then the variables given with `env` (a shell's `env -i`).
    pub fn env_clear(mut self) -> Self {
        self.clear_env = true;
        self
    }

    /// Text written to the child's standard input (a secret goes here, never on the command line).
    /// Only `capture` honours it.
    pub fn stdin_text(mut self, text: impl Into<String>) -> Self {
        self.stdin = Some(text.into());
        self
    }

    /// The line echoed before the command runs.
    pub fn line(&self) -> String {
        let mut parts = vec![quote(&self.prog)];
        parts.extend(self.args.iter().map(|a| quote(a)));
        format!("+ {}", parts.join(" "))
    }

    /// The command as the standard library has it, for a caller that starts it in its own way.
    pub fn command(&self) -> Command {
        let mut c = Command::new(&self.prog);
        c.args(&self.args);
        c.current_dir(root().join(self.dir.as_deref().unwrap_or(Path::new(""))));
        if self.clear_env {
            c.env_clear();
        }
        for (name, _) in std::env::vars_os() {
            if name.to_str().is_some_and(is_leaked_var) {
                c.env_remove(name);
            }
        }
        for (k, v) in &self.envs {
            c.env(k, v);
        }
        c
    }

    /// Runs it with the terminal's streams and fails, with its line and exit code, unless it exits 0.
    pub fn run(&self) -> Result<()> {
        eprintln!("{}", self.line());
        let st = self
            .command()
            .status()
            .with_context(|| format!("start {}", self.prog))?;
        if st.success() {
            return Ok(());
        }
        let line = self.line();
        let line = line.trim_start_matches("+ ");
        match st.code() {
            Some(code) => bail!("`{line}` failed (exit {code})"),
            None => bail!("`{line}` was stopped by a signal"),
        }
    }

    /// Runs it like `run`, with its standard output discarded (a shell's `cmd > /dev/null`).
    pub fn run_quiet(&self) -> Result<()> {
        eprintln!("{}", self.line());
        let st = self
            .command()
            .stdout(Stdio::null())
            .status()
            .with_context(|| format!("start {}", self.prog))?;
        if st.success() {
            return Ok(());
        }
        bail!("`{}` failed ({st})", self.line().trim_start_matches("+ "))
    }

    /// Runs it, returns its standard output; its standard error stays on the terminal.
    pub fn output(&self) -> Result<String> {
        eprintln!("{}", self.line());
        let out = self
            .command()
            .stderr(Stdio::inherit())
            .output()
            .with_context(|| format!("start {}", self.prog))?;
        if !out.status.success() {
            bail!(
                "`{}` failed ({})",
                self.line().trim_start_matches("+ "),
                out.status
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

/// What a command printed and how it ended.
pub struct Captured {
    /// The exit code; `None` when a signal stopped it.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Captured {
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// Standard output, then standard error (a shell's `2>&1`, grouped).
    pub fn combined(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

impl Cmd {
    /// Runs it with both output streams captured, and `stdin_text` on its standard input. It echoes
    /// nothing and fails only when the command cannot start: the caller reads the exit code.
    pub fn capture(&self) -> Result<Captured> {
        use std::io::Write;
        let mut c = self.command();
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        c.stdin(if self.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        let mut child = c.spawn().with_context(|| format!("start {}", self.prog))?;
        if let (Some(text), Some(mut pipe)) = (&self.stdin, child.stdin.take()) {
            // A child that exits early closes the pipe: its exit code is the answer then.
            let _ = pipe.write_all(text.as_bytes());
        }
        let out = child
            .wait_with_output()
            .with_context(|| format!("wait for {}", self.prog))?;
        Ok(Captured {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}

/// A file put back as it was when this is dropped (also when a step failed with an error). A
/// self-test that plants a fault in a tracked file holds one per file.
pub struct FileGuard {
    path: PathBuf,
    content: Vec<u8>,
}

impl FileGuard {
    /// Remembers the file at `rel` (a path from the root).
    pub fn new(rel: &str) -> Result<Self> {
        let path = root().join(rel);
        let content = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        Ok(Self { path, content })
    }

    /// The text of the file as it was.
    pub fn original(&self) -> String {
        String::from_utf8_lossy(&self.content).into_owned()
    }

    /// Replaces the file's content.
    pub fn write(&self, text: &str) -> Result<()> {
        std::fs::write(&self.path, text).with_context(|| format!("write {}", self.path.display()))
    }
}

impl Drop for FileGuard {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.path, &self.content);
    }
}

static TMP_COUNTER: AtomicU32 = AtomicU32::new(0);

/// A temporary directory, removed when dropped.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(label: &str) -> Result<Self> {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("xtask-{}-{n}-{label}", std::process::id()));
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        Ok(Self(dir))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Every file under `dir` (relative to the root) with the extension, sorted, as paths from the root.
pub fn files_with_ext(dir: &str, ext: &str) -> Vec<String> {
    fn walk(base: &Path, rel: &str, ext: &str, out: &mut Vec<String>) {
        let Ok(rd) = std::fs::read_dir(base) else {
            return;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let rel_path = format!("{rel}/{name}");
            let p = e.path();
            if p.is_dir() {
                walk(&p, &rel_path, ext, out);
            } else if name.ends_with(&format!(".{ext}")) {
                out.push(rel_path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&root().join(dir), dir, ext, &mut out);
    out.sort();
    out
}

/// Downloads `url` to `path` with curl (`-sSfL`: quiet, show errors, fail on an HTTP error, follow redirects).
pub fn curl_to(url: &str, path: &Path) -> Result<()> {
    Cmd::new("curl")
        .arg("-sSfL")
        .arg("-o")
        .arg(path)
        .arg(url)
        .run()
}

/// The lower-case hex sha256 of a file's bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl Cmd {
    /// Runs it with nothing echoed and its standard error discarded: its standard output, or `None`
    /// when it fails or cannot start (a shell's `cmd 2>/dev/null`).
    pub fn output_quiet(&self) -> Option<String> {
        let out = self.command().stderr(Stdio::null()).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

impl Cmd {
    /// Runs it with the terminal's streams and returns its exit code (`-1` when a signal stopped it).
    pub fn exit_code(&self) -> Result<i32> {
        eprintln!("{}", self.line());
        let st = self
            .command()
            .status()
            .with_context(|| format!("start {}", self.prog))?;
        Ok(st.code().unwrap_or(-1))
    }
}

impl Cmd {
    /// `capture`, but each line of its standard output goes to `each` as it comes, and `stdout` stays empty.
    pub fn follow(&self, mut each: impl FnMut(&str)) -> Result<Captured> {
        use std::io::{BufRead, BufReader, Read, Write};
        let mut child = self
            .command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("start {}", self.prog))?;
        if let (Some(text), Some(mut pipe)) = (&self.stdin, child.stdin.take()) {
            let _ = pipe.write_all(text.as_bytes());
        }
        if let Some(out) = child.stdout.take() {
            for line in BufReader::new(out).lines() {
                each(&line.with_context(|| format!("read what {} prints", self.prog))?);
            }
        }
        let mut stderr = String::new();
        if let Some(mut err) = child.stderr.take() {
            err.read_to_string(&mut stderr)?;
        }
        let status = child
            .wait()
            .with_context(|| format!("wait for {}", self.prog))?;
        Ok(Captured {
            code: status.code(),
            stdout: String::new(),
            stderr,
        })
    }
}

/// A child that runs in the background (a stub server, a port-forward), stopped when this is dropped.
pub struct Background(std::process::Child);

impl Background {
    /// Whether the child still runs.
    pub fn alive(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Cmd {
    /// Starts it in the background, with nothing on its input and its standard output discarded.
    pub fn spawn(&self) -> Result<Background> {
        self.command()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .map(Background)
            .with_context(|| format!("start {}", self.prog))
    }
}

/// Sets the mode of a file or a directory, whatever the umask is. The jobs that need it run on Linux; the xtask itself
/// also builds on Windows, where this is an error and never a silent success.
pub fn set_mode(path: &Path, mode: u32) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
            .with_context(|| format!("chmod {mode:o} {}", path.display()))
    }
    #[cfg(not(unix))]
    bail!("no mode {mode:o} for {} on this system", path.display())
}

/// Writes a new file that only its owner can read, from the moment it exists. As `set_mode`, an error on Windows.
pub fn write_private(path: &Path, content: &[u8]) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut file| file.write_all(content))
            .with_context(|| format!("write {}", path.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = content;
        bail!("no private file {} on this system", path.display())
    }
}

/// A variable of the environment, or its default when it is unset or empty.
pub fn env_or(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// The `ok` and `FAIL` lines of a test that runs against something real.
#[derive(Default)]
pub struct Report {
    failed: usize,
}

impl Report {
    pub fn ok(&mut self, message: impl AsRef<str>) {
        println!("ok   {}", message.as_ref());
    }

    pub fn bad(&mut self, message: impl AsRef<str>) {
        println!("FAIL {}", message.as_ref());
        self.failed += 1;
    }

    /// One line: `good` when it passed, `bad` when it did not.
    pub fn check(&mut self, passed: bool, good: impl AsRef<str>, bad: impl AsRef<str>) {
        if passed {
            self.ok(good);
        } else {
            self.bad(bad);
        }
    }

    pub fn failed(&self) -> bool {
        self.failed > 0
    }

    /// The end of the test: an error when a line failed.
    pub fn verdict(&self, name: &str) -> Result<()> {
        if self.failed() {
            bail!("{name} FAILED ({} of its checks)", self.failed);
        }
        println!("{name} passed");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaked_variables_are_the_ones_cargo_run_sets() {
        assert!(is_leaked_var("RUSTUP_TOOLCHAIN"));
        assert!(is_leaked_var("CARGO_PKG_NAME"));
        assert!(!is_leaked_var("CARGO_HOME"));
        assert!(!is_leaked_var("CARGO_TARGET_DIR"));
    }

    #[test]
    fn capture_reads_both_streams_the_code_and_the_input() {
        let out = Cmd::new("sh")
            .args(["-c", "cat; echo out; echo err >&2; exit 3"])
            .stdin_text("in\n")
            .capture()
            .unwrap();
        assert_eq!(out.code, Some(3));
        assert!(!out.success());
        assert_eq!(out.stdout, "in\nout\n");
        assert_eq!(out.stderr, "err\n");
        assert_eq!(out.combined(), "in\nout\nerr\n");
    }

    #[test]
    fn a_cleared_environment_keeps_only_what_is_given() {
        let out = Cmd::new("/usr/bin/env")
            .env_clear()
            .env("ONLY", "1")
            .capture()
            .unwrap();
        assert_eq!(out.stdout, "ONLY=1\n");
    }

    #[test]
    fn a_report_fails_when_one_line_failed() {
        let mut r = Report::default();
        r.check(true, "a", "b");
        assert!(!r.failed() && r.verdict("x").is_ok());
        r.check(false, "a", "b");
        r.ok("c");
        assert!(r.failed() && r.verdict("x").is_err());
    }

    #[test]
    fn a_child_in_the_background_ends_with_its_guard() {
        let mut child = Cmd::new("sleep").arg("60").spawn().unwrap();
        assert!(child.alive());
        let pid = child.0.id();
        drop(child);
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }

    #[test]
    fn a_file_guard_puts_the_file_back_when_dropped() {
        let dir = TempDir::new("guard").unwrap();
        let file = dir.path().join("f.txt");
        std::fs::write(&file, "before").unwrap();
        // `FileGuard::new` takes a path from the root: an absolute one replaces the root in `join`.
        let guard = FileGuard::new(file.to_str().unwrap()).unwrap();
        guard.write("after").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "after");
        assert_eq!(guard.original(), "before");
        drop(guard);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "before");
    }

    #[test]
    fn a_command_line_quotes_what_needs_it() {
        let c = Cmd::new("echo").args(["a b", "c"]);
        assert_eq!(c.line(), "+ echo 'a b' c");
    }

    #[cfg(unix)]
    #[test]
    fn a_private_file_is_never_readable_by_others_and_never_replaces_one() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("write-private").unwrap();
        let file = dir.path().join("secret");
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        write_private(&file, b"x").unwrap();
        assert_eq!(mode(&file), 0o600);
        assert!(write_private(&file, b"y").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"x");
        set_mode(&file, 0o444).unwrap();
        assert_eq!(mode(&file), 0o444);
    }
}
