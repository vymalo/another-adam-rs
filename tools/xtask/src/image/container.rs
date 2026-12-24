//! A container under test, and the stub model it talks to.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

use crate::util::{Background, Captured, Cmd, Report, env_or, root};

/// The bearer token of the agents under test. It opens nothing else.
pub const TOKEN: &str = "smoke-token";

/// `docker ARGS`: its standard output, trimmed.
pub fn docker<const N: usize>(args: [&str; N]) -> Result<String> {
    let out = Cmd::new("docker").args(args).capture()?;
    if !out.success() {
        bail!("docker {}: {}", args.join(" "), out.stderr.trim());
    }
    Ok(out.stdout.trim().to_string())
}

/// Copies binaries of /usr/local/bin as the image ships them, not as a rebuild would make them.
pub fn copy_binaries(image: &str, names: &[&str], to: &Path) -> Result<()> {
    let made = Container::named(docker(["create", image])?);
    for name in names {
        let from = format!("{}:/usr/local/bin/{name}", made.name);
        docker(["cp", &from, &to.join(name).to_string_lossy()])?;
    }
    Ok(())
}

/// Whether `file` calls the binary static, and what it says.
pub fn is_static(file: &Path) -> Result<(bool, String)> {
    let out = Cmd::new("file").arg("-b").arg(file).capture()?;
    let what = out.stdout.trim().to_string();
    let linked = ["statically linked", "static-pie linked"]
        .iter()
        .any(|w| what.contains(w));
    Ok((out.success() && linked, what))
}

/// The folder that holds the stub model and the check of the GitHub MCP server's tools.
pub fn coder_tests() -> std::path::PathBuf {
    root().join("docker/coder/test")
}

/// A container, removed when this is dropped.
pub struct Container {
    pub name: String,
}

impl Container {
    pub fn named(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }

    fn remove(&self) {
        let _ = Cmd::new("docker").args(["rm", "-f", &self.name]).capture();
    }

    /// Starts it, on the host's network, in the place of the one that was there.
    pub fn start(&self, args: &[String]) -> Result<()> {
        self.remove();
        let out = Cmd::new("docker")
            .args(["run", "-d", "--name", &self.name, "--network", "host"])
            .args(args)
            .capture()?;
        if !out.success() {
            bail!("start {}: {}", self.name, out.stderr.trim());
        }
        Ok(())
    }

    pub fn logs(&self) -> String {
        Cmd::new("docker")
            .args(["logs", &self.name])
            .capture()
            .map(|out| out.combined())
            .unwrap_or_default()
    }

    pub fn print_logs(&self, lines: usize) {
        println!("--- container logs ---");
        let logs = self.logs();
        let all: Vec<&str> = logs.lines().collect();
        for line in &all[all.len().saturating_sub(lines)..] {
            println!("{line}");
        }
    }

    /// `docker exec NAME ARGS`.
    pub fn exec(&self, args: &[&str]) -> Result<Captured> {
        Cmd::new("docker")
            .args(["exec", &self.name])
            .args(args)
            .capture()
    }

    /// Whether a line of shell succeeds in a login shell of the container.
    pub fn login_shell(&self, script: &str) -> bool {
        self.exec(&["bash", "-lc", script])
            .is_ok_and(|out| out.success())
    }

    /// SIGTERM through tini: a graceful exit, code 0, within 15 s, and no panic in the logs.
    pub fn check_stop(&self, report: &mut Report) -> Result<()> {
        let started = Instant::now();
        docker(["stop", "--timeout", "30", &self.name])?;
        let took = started.elapsed();
        let code = docker(["inspect", "--format", "{{.State.ExitCode}}", &self.name])?;
        report.check(
            code == "0",
            "SIGTERM exits 0",
            format!("exit code {code} after SIGTERM, want 0"),
        );
        let secs = took.as_secs();
        report.check(
            took < Duration::from_secs(16),
            format!("SIGTERM shutdown took {secs}s (<= 15 s)"),
            format!("SIGTERM shutdown took {secs}s, want <= 15 s"),
        );
        report.check(
            !self.logs().to_lowercase().contains("panicked"),
            "no panic in the logs",
            "the logs contain a panic",
        );
        Ok(())
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        self.remove();
    }
}

/// The stub model, and the settings that point an agent at it.
pub struct Stub {
    _model: Background,
    env: Vec<String>,
}

impl Stub {
    /// Starts the stub model. `port` is the one the agent listens on.
    pub fn start(port: &str) -> Result<Self> {
        let model_port = env_or("MODEL_PORT", "18080");
        let model = Cmd::new("python3")
            .arg(coder_tests().join("fake-model.py"))
            .arg(&model_port)
            .spawn()?;
        let database = env_or(
            "DATABASE_URL",
            "postgres://postgres:postgres@127.0.0.1:5432/postgres",
        );
        let env = [
            format!("DATABASE_URL={database}"),
            format!("MODEL_BASE_URL=http://127.0.0.1:{model_port}/v1"),
            "MODEL_API_KEY=smoke-key".into(),
            "MODEL=fake-model".into(),
            format!("MODEL_WIRE={}", env_or("MODEL_WIRE", "responses")),
            format!("A2A_BEARER_TOKENS={TOKEN}"),
            format!("PUBLIC_URL=http://127.0.0.1:{port}/"),
            format!("LISTEN_ADDR=127.0.0.1:{port}"),
        ];
        Ok(Self {
            _model: model,
            env: env.to_vec(),
        })
    }

    /// The `-e` arguments of an agent: the image's defaults, or with the standard bindings and the docs opted in (ADR
    /// 0108).
    pub fn args(&self, standard: bool) -> Vec<String> {
        let opted = ["A2A_BINDINGS=standard", "A2A_DOCS=true"];
        let opted = opted.iter().filter(|_| standard).map(|s| s.to_string());
        self.env
            .iter()
            .cloned()
            .chain(opted)
            .flat_map(|pair| ["-e".to_string(), pair])
            .collect()
    }
}

/// Runs the body of a smoke test, prints the container's logs when it failed, and gives its verdict.
pub fn smoke(
    name: &str,
    container: &Container,
    body: impl FnOnce(&mut Report) -> Result<()>,
) -> Result<()> {
    let mut report = Report::default();
    let ended = body(&mut report);
    if ended.is_err() || report.failed() {
        container.print_logs(80);
    }
    ended?;
    report.verdict(name)
}
