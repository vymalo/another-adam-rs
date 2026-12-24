//! What must be put right when a job ends, also when it is killed: a program it started, a container it started on
//! other settings, a directory it made.
//!
//! A signal ends xtask without running a destructor, so the work is given to a second process, `cargo xtask afterwards`.
//! It is in a process group of its own, which Ctrl-C does not reach, and it holds the read end of a pipe. The pipe
//! closes when the job ends, however it ends. Then it does what it was told, the last thing first.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::util::Cmd;

const FORGET: &str = "forget";

#[derive(Debug, PartialEq)]
pub enum Step {
    /// Ends one process.
    Stop(u32),
    /// Ends a process group, first with TERM and a second later with KILL.
    StopGroup(u32),
    /// Starts a service of the dev stack on the settings of the caller's environment.
    Up(String),
    /// Takes the stack of the benchmark's dry run down, with its volumes.
    BenchDown,
    Remove(PathBuf),
}

impl Step {
    fn line(&self) -> String {
        match self {
            Step::Stop(pid) => format!("stop {pid}"),
            Step::StopGroup(pid) => format!("stop-group {pid}"),
            Step::Up(service) => format!("up {service}"),
            Step::BenchDown => "bench-down .".into(),
            Step::Remove(path) => format!("remove {}", path.display()),
        }
    }

    fn parse(line: &str) -> Result<Self> {
        let (what, of) = line.split_once(' ').context("a step has two words")?;
        // 0 and 1 name no child: as a group, `kill` would read them as its own group and as everything.
        let pid = || match of.parse() {
            Ok(pid) if pid > 1 => Ok(pid),
            _ => bail!("'{of}' is no process of a job"),
        };
        Ok(match what {
            "stop" => Step::Stop(pid()?),
            "stop-group" => Step::StopGroup(pid()?),
            "up" => Step::Up(of.into()),
            "bench-down" => Step::BenchDown,
            "remove" => Step::Remove(of.into()),
            _ => bail!("no step '{what}'"),
        })
    }

    fn run(&self) -> Result<()> {
        // The process may be gone already: that is what was wanted.
        let kill = |signal: &str, whom: String| {
            // The shell's own: a small image has no kill program.
            let kill = ["-c", "kill \"$1\" \"$2\"", "sh", signal, &whom];
            Cmd::new("sh").args(kill).capture().map(drop)
        };
        match self {
            Step::Stop(pid) => kill("-TERM", pid.to_string()),
            Step::StopGroup(pid) => {
                kill("-TERM", format!("-{pid}"))?;
                std::thread::sleep(Duration::from_secs(1));
                kill("-KILL", format!("-{pid}"))
            }
            Step::Up(service) => up(service, &[]).with_context(|| {
                format!(
                    "could not restore {service}: run: docker compose --profile app up -d {service}"
                )
            }),
            Step::BenchDown => {
                let out = Cmd::new("node")
                    .args(["bench/bin/bench.mjs", "dry-run", "--down"])
                    .capture()?;
                if !out.success() {
                    bail!("the stack may still be up: docker compose -p adam-bench down --volumes");
                }
                Ok(())
            }
            Step::Remove(path) => match std::fs::remove_dir_all(path) {
                Err(e) if path.exists() => {
                    Err(e).with_context(|| format!("remove {} by hand", path.display()))
                }
                _ => Ok(()),
            },
        }
    }
}

/// `docker compose --profile app up` of a service with these variables over the caller's, until it is healthy.
pub fn up(service: &str, vars: &[(&str, &str)]) -> Result<()> {
    let args = [
        "compose",
        "--profile",
        "app",
        "up",
        "-d",
        "--no-build",
        "--wait",
        service,
    ];
    let cmd = Cmd::new("docker").args(args);
    let out = vars
        .iter()
        .fold(cmd, |cmd, (k, v)| cmd.env(k, v))
        .capture()?;
    if !out.success() {
        let said = out.stderr.trim();
        bail!("docker compose up {service} failed: {}", tail(said, 600));
    }
    Ok(())
}

/// The end of a text, for a message.
pub fn tail(text: &str, chars: usize) -> String {
    let skip = text.chars().count().saturating_sub(chars);
    text.chars().skip(skip).collect()
}

/// The steps to do when this is dropped or the process dies.
pub struct Afterwards {
    helper: Child,
    pipe: Option<ChildStdin>,
}

impl Afterwards {
    pub fn new() -> Result<Self> {
        Self::with(&[])
    }

    /// The steps run with these variables over the job's own.
    pub fn with(vars: &[(&str, &str)]) -> Result<Self> {
        let xtask = std::env::current_exe().context("find xtask")?;
        let mut cmd = Command::new(xtask);
        cmd.arg("afterwards")
            .envs(vars.iter().copied())
            .stdin(Stdio::piped());
        own_group(&mut cmd);
        let mut helper = cmd.spawn().context("start xtask afterwards")?;
        let pipe = helper.stdin.take();
        Ok(Self { helper, pipe })
    }

    fn tell(&mut self, line: &str) -> Result<()> {
        let pipe = self.pipe.as_mut().context("the helper has no input")?;
        writeln!(pipe, "{line}").context("tell the helper what to do")
    }

    pub fn then(&mut self, step: &Step) -> Result<()> {
        self.tell(&step.line())
    }

    /// Nothing is left to do.
    pub fn forget(&mut self) -> Result<()> {
        self.tell(FORGET)
    }
}

impl Drop for Afterwards {
    fn drop(&mut self) {
        drop(self.pipe.take());
        let _ = self.helper.wait();
    }
}

/// Starts the command in a process group of its own, named after its pid.
pub fn own_group(cmd: &mut Command) {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(cmd, 0);
    #[cfg(not(unix))]
    let _ = cmd;
}

/// A server that ends with the job.
pub struct Server {
    // Dropped first: the pid stays the child's own until `child` is waited for.
    after: Option<Afterwards>,
    child: Child,
}

impl Server {
    /// Starts it with its output in the file `log`.
    pub fn start(cmd: &mut Command, log: &Path) -> Result<Self> {
        let mut after = Afterwards::new()?;
        let out = std::fs::File::create(log).with_context(|| format!("write {}", log.display()))?;
        let child = cmd
            .stdin(Stdio::null())
            .stdout(out.try_clone()?)
            .stderr(out)
            .spawn()
            .with_context(|| format!("start {}", cmd.get_program().display()))?;
        after.then(&Step::Stop(child.id()))?;
        Ok(Self {
            after: Some(after),
            child,
        })
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // A server that ended by itself was waited for by `alive`, and its pid may be another's by now.
        if !self.alive()
            && let Some(after) = &mut self.after
        {
            let _ = after.forget();
        }
        drop(self.after.take());
        let _ = self.child.wait();
    }
}

/// The steps of the lines read, in the order to do them.
fn steps(lines: impl Iterator<Item = String>) -> Vec<Result<Step>> {
    let mut steps = Vec::new();
    for line in lines {
        if line == FORGET {
            steps.clear();
        } else {
            steps.push(Step::parse(&line));
        }
    }
    steps.reverse();
    steps
}

/// The helper: waits for the end of its input, then does the steps. One that fails does not stop the next.
pub fn run() -> Result<()> {
    let mut failed = 0;
    for step in steps(std::io::stdin().lock().lines().map_while(Result::ok)) {
        if let Err(e) = step.and_then(|s| s.run()) {
            eprintln!("{e:#}");
            failed += 1;
        }
    }
    if failed > 0 {
        bail!("{failed} thing(s) to put right by hand");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_survives_the_pipe() {
        for step in [
            Step::Stop(42),
            Step::StopGroup(43),
            Step::Up("agent".into()),
            Step::BenchDown,
            Step::Remove("/tmp/a folder".into()),
        ] {
            assert_eq!(Step::parse(&step.line()).unwrap(), step);
        }
    }

    #[test]
    fn a_pid_that_names_more_than_a_child_is_refused() {
        for line in ["stop-group 0", "stop-group 1", "stop -1", "stop x", "stop"] {
            assert!(Step::parse(line).is_err(), "{line}");
        }
    }

    #[test]
    fn the_last_step_is_done_first_and_a_forgotten_one_never() {
        let lines = ["stop 5", "forget", "remove /a", "stop 7"].map(String::from);
        let steps: Vec<_> = steps(lines.into_iter())
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(steps, [Step::Stop(7), Step::Remove("/a".into())]);
    }
}
