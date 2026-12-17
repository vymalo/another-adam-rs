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
}

impl Cmd {
    pub fn new(prog: impl AsRef<OsStr>) -> Self {
        Self {
            prog: prog.as_ref().to_string_lossy().into_owned(),
            args: Vec::new(),
            envs: Vec::new(),
            dir: None,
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

    /// The line echoed before the command runs.
    pub fn line(&self) -> String {
        let mut parts = vec![quote(&self.prog)];
        parts.extend(self.args.iter().map(|a| quote(a)));
        format!("+ {}", parts.join(" "))
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.prog);
        c.args(&self.args);
        c.current_dir(root().join(self.dir.as_deref().unwrap_or(Path::new(""))));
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
    fn a_command_line_quotes_what_needs_it() {
        let c = Cmd::new("echo").args(["a b", "c"]);
        assert_eq!(c.line(), "+ echo 'a b' c");
    }
}
