//! adam-agent with a folder, in the coder image (its one binary, in the default `chat` profile) or in the slim agent
//! image (docker/agent/Dockerfile).
//!
//! It refuses to start without an agent folder (exit 78). With the example folder mounted it starts as uid 10001 under
//! tini and serves that folder's card with fail-closed auth: by default no standard A2A binding and no docs, and with
//! `A2A_BINDINGS=standard` and `A2A_DOCS=true` (ADR 0108) both bindings, the docs and a task completed against the stub
//! model. It exits 0 on SIGTERM within 15 s.
//!
//! The slim image has no shell, so nothing is run inside it: the checks read `docker inspect` and the host's `/proc`.
//! It must also hold no shell and no toolchain, and its binaries are static.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use super::container::{Container, Stub, TOKEN, copy_binaries, docker, is_static, smoke};
use super::http::{self, Expect};
use crate::util::{Cmd, Report, TempDir, env_or, root};

/// The image adam-agent is in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Image {
    Coder,
    Slim,
}

impl Image {
    /// The arguments of `docker run` around the image that start adam-agent.
    fn command(self, image: &str) -> (Vec<String>, Vec<String>) {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect();
        match self {
            Self::Coder => (
                words(&["--entrypoint", "tini"]),
                words(&[image, "--", "adam-agent"]),
            ),
            Self::Slim => (Vec::new(), words(&[image])),
        }
    }
}

/// What the image does not carry: no shell, no git, no toolchain. Its binaries are static.
fn check_slim(image: &str, report: &mut Report) -> Result<()> {
    for tool in ["sh", "bash", "git", "cargo", "node"] {
        let mut found = false;
        for dir in ["/usr/bin", "/bin"] {
            let entrypoint = format!("{dir}/{tool}");
            found |= Cmd::new("docker")
                .args(["run", "--rm", "--entrypoint", &entrypoint, image])
                .capture()?
                .success();
        }
        report.check(
            !found,
            format!("the image has no {tool}"),
            format!("the image carries {tool}"),
        );
    }
    let work = TempDir::new("agent-image-smoke")?;
    let binaries = ["adam-agent", "tini"];
    copy_binaries(image, &binaries, work.path())?;
    for name in binaries {
        let (linked, what) = is_static(&work.path().join(name))?;
        report.check(
            linked,
            format!("{name} is static"),
            format!("{name} is not static: {what}"),
        );
    }
    let user = docker(["inspect", "--format", "{{.Config.User}}", image])?;
    report.check(
        user == "10001:10001",
        "the image runs as 10001:10001",
        format!("the image's user is '{user}', want 10001:10001"),
    );
    Ok(())
}

/// The processes of the container, asked from inside.
fn check_processes_inside(container: &Container, report: &mut Report) -> Result<()> {
    let uid = container.exec(&["id", "-u"])?.stdout.trim().to_string();
    check_uid(&uid, report);
    report.check(
        container.login_shell("command -v tini && command -v adam-agent"),
        "tini and adam-agent are on PATH in a login shell",
        "tini or adam-agent is missing from PATH in a login shell",
    );
    let first = container.exec(&["cat", "/proc/1/comm"])?;
    check_tini(first.stdout.trim(), report);
    Ok(())
}

pub fn check_uid(uid: &str, report: &mut Report) {
    report.check(
        uid == "10001",
        "runs as uid 10001",
        format!("runs as uid {uid}, want 10001"),
    );
}

pub fn check_tini(first: &str, report: &mut Report) {
    report.check(
        first == "tini",
        "tini is PID 1",
        format!("PID 1 is {first}, want tini"),
    );
}

/// The real uid in the text of `/proc/<pid>/status`.
fn uid_of(status: &str) -> Option<&str> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))?
        .split_whitespace()
        .next()
}

/// The processes of a container with no shell, read in the host's `/proc`.
fn check_processes_outside(container: &Container, report: &mut Report) -> Result<()> {
    let pid = docker(["inspect", "--format", "{{.State.Pid}}", &container.name])?;
    let read = |rel: String| {
        std::fs::read_to_string(format!("/proc/{rel}"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };
    let status = read(format!("{pid}/status"));
    check_uid(uid_of(&status).unwrap_or("?"), report);
    check_tini(&read(format!("{pid}/comm")), report);
    let children = read(format!("{pid}/task/{pid}/children"));
    let child = children.split_whitespace().next().unwrap_or("none");
    report.check(
        read(format!("{child}/comm")) == "adam-agent",
        "adam-agent is the child of tini",
        "adam-agent is not the child of tini",
    );
    Ok(())
}

fn folder() -> Result<PathBuf> {
    let default = root().join("dev/agents/assistant/agent");
    let folder = PathBuf::from(env_or("AGENT_FOLDER", &default.to_string_lossy()));
    if !folder.join("instructions.md").is_file() {
        bail!(
            "{}/instructions.md does not exist (AGENT_FOLDER is the agent/ folder)",
            folder.display()
        );
    }
    folder
        .canonicalize()
        .with_context(|| format!("find {}", folder.display()))
}

pub fn run(image: &str, which: Image) -> Result<()> {
    let folder = folder()?;
    let (name, title) = match which {
        Image::Coder => ("agent-smoke", "agent container smoke"),
        Image::Slim => ("agent-image-smoke", "agent image smoke"),
    };
    let port = env_or("AGENT_PORT", "8080");
    let base = format!("http://127.0.0.1:{port}");
    let container = Container::named(name);
    smoke(title, &container, |report| {
        // No folder, no agent: the binary has no embedded default and says what to set.
        let (before, after) = which.command(image);
        let out = Cmd::new("docker")
            .args(["run", "--rm"])
            .args(&before)
            .args(&after)
            .capture()?;
        let code = out.code.unwrap_or(-1);
        report.check(
            code == 78,
            "adam-agent without ADAM_AGENT_DIR exits 78",
            format!("adam-agent without ADAM_AGENT_DIR exits {code}, want 78"),
        );
        let said = out.combined();
        report.check(
            said.contains("ADAM_AGENT_DIR is required"),
            "it names the variable it needs",
            format!("its failure does not say that ADAM_AGENT_DIR is required: {said}"),
        );
        if which == Image::Slim {
            check_slim(image, report)?;
        }

        let stub = Stub::start(&port)?;
        for standard in [false, true] {
            let mut args = before.clone();
            args.extend([
                "-v".into(),
                format!("{}:/etc/adam/agent:ro", folder.display()),
                "-e".into(),
                "ADAM_AGENT_DIR=/etc/adam/agent".into(),
            ]);
            args.extend(stub.args(standard));
            args.extend(after.clone());
            container.start(&args)?;
            let expect = Expect {
                standard,
                name: "Assistant".into(),
                skill: "conversation".into(),
                ..Expect::from_env()?
            };
            let failed = http::run(&base, TOKEN, &expect)?.failed();
            report.check(
                !failed,
                format!("http smoke passed (standard bindings: {standard})"),
                format!("http smoke FAILED (standard bindings: {standard})"),
            );
        }

        match which {
            Image::Coder => check_processes_inside(&container, report)?,
            Image::Slim => check_processes_outside(&container, report)?,
        }
        report.check(
            container.logs().contains(r#""message":"agent files""#),
            "it logged which agent files it runs",
            "no `agent files` line in the logs",
        );
        container.check_stop(report)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uid_is_the_real_one() {
        let status = "Name:\ttini\nUid:\t10001\t0\t0\t0\nGid:\t1\t1\t1\t1\n";
        assert_eq!(uid_of(status), Some("10001"));
        assert_eq!(uid_of("Name:\tx\n"), None);
    }

    #[test]
    fn the_coder_image_needs_the_binary_named_and_the_slim_one_does_not() {
        let (before, after) = Image::Coder.command("i");
        assert_eq!(before, ["--entrypoint", "tini"]);
        assert_eq!(after, ["i", "--", "adam-agent"]);
        assert_eq!(Image::Slim.command("i"), (vec![], vec!["i".to_string()]));
    }
}
