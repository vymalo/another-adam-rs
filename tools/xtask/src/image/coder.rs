//! The coder image as the coder: it starts as uid 10001 under tini with the tools on PATH, serves A2A with fail-closed
//! auth, takes a task to completed against the stub model, and exits 0 on SIGTERM within 15 s. The coder is started
//! twice: with the defaults (no standard A2A binding, no docs) and with `A2A_BINDINGS=standard` and `A2A_DOCS=true` (ADR
//! 0108).
//!
//! A second container of the same image is the GitHub MCP server, the sidecar of the chart's pod: the coder's shipped
//! agent files read it over http at 127.0.0.1:8082, with no credential in the file and none in the server. `MCP_PORT`
//! has to be the port the shipped mcp.json names. `EXPECT_REVISION`, when set, is the commit the image was built from
//! (its build argument `ADAM_BUILD_REVISION`), which the card must say.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use regex::Regex;

use super::agent::{check_tini, check_uid};
use super::container::{Container, Stub, TOKEN, coder_tests, smoke};
use super::http::{self, Expect};
use crate::util::{Cmd, Report, env_or};

/// What a login shell of the container must answer: a script, what it proves, and what its failure means.
const SHELL_CHECKS: [(&str, &str, &str); 5] = [
    (
        "git --version && opencode --version && github-mcp-server --version && command -v tini && command -v adam-agent",
        "git, opencode, github-mcp-server, tini and adam-agent are on PATH in a login shell",
        "a tool is missing from PATH in a login shell",
    ),
    // ADR 0040: pnpm and cargo write under /cache, a directory the runtime user owns with the sticky bit, where a
    // deployment mounts the shared volume; installed binaries stay in the home.
    (
        r#"test -O /cache && test -w /cache && test -k /cache && test "$CARGO_HOME" = /cache/cargo && test "$CARGO_INSTALL_ROOT" = "$HOME/.cargo" && test "$(pnpm config get store-dir)" = /cache/pnpm-store"#,
        "the package caches are under /cache and installed binaries stay in the home",
        "the package caches are not under /cache (ADR 0040)",
    ),
    // The workspace image ships no npm and no npx (vymalo/another-agentic-images#35): the coder needs neither, and the
    // global tools it uses are installed. Node and corepack stay.
    (
        r#"test -z "$(command -v npm)" && test -z "$(command -v npx)" && test ! -e /usr/local/lib/node_modules/npm && node --version && corepack --version && typescript-language-server --version && pyright --version"#,
        "no npm and no npx in the image; node, corepack, typescript-language-server and pyright answer",
        "the image has npm or npx, or lost node, corepack or a language server",
    ),
    // The language servers of ADR 0091 and the pinned Python came with another-agentic-images#41 and #42.
    (
        r#"for c in taplo yaml-language-server vscode-json-language-server bash-language-server docker-langserver clangd shellcheck; do command -v "$c" >/dev/null || exit 1; done; test "$(command -v python3)" = /opt/python/bin/python3 && python3 --version"#,
        "taplo, yaml, json, bash and docker language servers, clangd, shellcheck and /opt/python/bin/python3 are on PATH",
        "a language server of ADR 0091 or the pinned python3 is missing from PATH",
    ),
    // ADR 0052: the coder runs a repository's commands in this container or in a run pod.
    (
        r#"test -z "$(command -v devcontainer)" && test -z "$(command -v podman-remote)""#,
        "no devcontainer CLI and no container engine's client (ADR 0052)",
        "the image still carries a devcontainer CLI or a container engine's client (ADR 0052)",
    ),
];

const BINARIES: [&str; 6] = [
    "adam-agent",
    "adam-kube-exec",
    "adam-egress",
    "adam-git-sandbox",
    "adam-git",
    "github-mcp-server",
];

/// The sidecar, as the chart runs it: the same image, read-only, four toolsets, loopback, no credential.
fn start_mcp(sidecar: &Container, image: &str) -> Result<()> {
    let port = env_or("MCP_PORT", "8082");
    let args = [
        "--entrypoint",
        "tini",
        image,
        "--",
        "github-mcp-server",
        "http",
        "--read-only",
        "--toolsets",
        "context,repos,issues,pull_requests",
        "--listen-host",
        "127.0.0.1",
        "--port",
        &port,
    ];
    sidecar.start(&args.map(String::from))?;
    let url = format!("http://127.0.0.1:{port}/");
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(30) {
        let ask = Cmd::new("curl")
            .args(["-s", "-o", "/dev/null", "--max-time", "2", &url])
            .capture()?;
        if ask.success() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    sidecar.print_logs(20);
    bail!("the GitHub MCP server does not listen on {port}")
}

/// The image, and the coder that runs from it.
fn check_image(container: &Container, image: &str, report: &mut Report) -> Result<()> {
    let uid = container.exec(&["id", "-u"])?.stdout.trim().to_string();
    check_uid(&uid, report);
    for (script, good, bad) in SHELL_CHECKS {
        report.check(container.login_shell(script), good, bad);
    }
    for name in BINARIES {
        let there = container.exec(&["test", "-x", &format!("/usr/local/bin/{name}")])?;
        report.check(
            there.success(),
            format!("{name} is in /usr/local/bin"),
            format!("{name} is missing from /usr/local/bin"),
        );
    }
    // Local-process MCP servers are the deployment's to allow, and the coder above did not need them.
    let stdio = Cmd::new("docker")
        .args(["run", "--rm", "--entrypoint", "sh", image, "-c"])
        .arg(r#"printf %s "${MCP_ALLOW_STDIO:-}""#)
        .capture()?;
    report.check(
        stdio.success() && stdio.stdout.is_empty(),
        "the image does not allow local-process MCP servers: only the coder's deployment does",
        "the image sets MCP_ALLOW_STDIO: every agent of the image would allow local-process MCP servers",
    );
    let connected = Regex::new("connected to the MCP server.*github").expect("fixed");
    report.check(
        connected.is_match(&container.logs()),
        "the coder connected the GitHub MCP server",
        "the coder did not connect the GitHub MCP server",
    );
    // The image build runs the same script, where there is no cargo.
    let script = std::fs::read_to_string(coder_tests().join("github-mcp-tools.sh"))
        .context("read github-mcp-tools.sh")?;
    let tools = Cmd::new("docker")
        .args(["exec", "-i", &container.name, "sh", "-s"])
        .stdin_text(script)
        .capture()?;
    report.check(
        tools.success(),
        "the GitHub MCP server lists the tools of the allow-list and none that writes",
        format!(
            "the GitHub MCP server's tool list is not the allow-list: {}",
            tools.stderr.trim()
        ),
    );
    let first = container.exec(&["cat", "/proc/1/comm"])?;
    check_tini(first.stdout.trim(), report);
    Ok(())
}

pub fn run(image: &str) -> Result<()> {
    let port = env_or("CODER_PORT", "8080");
    let base = format!("http://127.0.0.1:{port}");
    let sidecar = Container::named("coder-smoke-github-mcp");
    let container = Container::named("coder-smoke");
    smoke("container smoke", &container, |report| {
        let stub = Stub::start(&port)?;
        start_mcp(&sidecar, image)?;
        for standard in [false, true] {
            let mut args: Vec<String> = [
                "-e",
                "ADAM_PROFILE=coder",
                "-e",
                "GITHUB_TOKEN=smoke-github-token",
            ]
            .map(String::from)
            .to_vec();
            args.extend(stub.args(standard));
            args.push(image.into());
            container.start(&args)?;
            let expect = Expect {
                standard,
                ..Expect::from_env()?
            };
            let failed = http::run(&base, TOKEN, &expect)?.failed();
            report.check(
                !failed,
                format!("http smoke passed (standard bindings: {standard})"),
                format!("http smoke FAILED (standard bindings: {standard})"),
            );
        }
        check_image(&container, image, report)?;
        container.check_stop(report)
    })
}
