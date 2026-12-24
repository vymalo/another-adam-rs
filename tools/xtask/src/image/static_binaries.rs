//! The binaries of the coder image are static and start in a foreign image.
//!
//! ADR 0053 decision 11: `adam-agent`, `adam-kube-exec`, `adam-egress`, `adam-git-sandbox` and `adam-git` are built for
//! x86_64-unknown-linux-musl and statically linked, so they start in any x86-64 Linux image whatever its C library (ADR
//! 0052 decision 10: the bench starts the coder from each task image). This takes the binaries from the image and, for
//! each, checks that `file` says it is static, that it carries mimalloc, its global allocator, and that it runs in
//! debian and alpine as uid 10001 with no configuration, ending on its own configuration error instead of a loader
//! error. Needs docker, `file` and `timeout`.

use std::path::Path;

use anyhow::{Context, Result};

use super::container::{copy_binaries, docker, is_static};
use crate::util::{Cmd, Report, TempDir};

/// A binary, its exit code with no configuration at all, and what it must say.
const BINARIES: [(&str, i32, &str); 5] = [
    ("adam-agent", 78, "ADAM_AGENT_DIR is required"),
    ("adam-kube-exec", 64, "expected run or shell"),
    ("adam-egress", 78, "invalid configuration"),
    ("adam-git-sandbox", 78, "invalid configuration"),
    ("adam-git", 78, "GIT_SANDBOX_SOCKET"),
];

/// The index digests of the tags, so a moving tag cannot change what runs.
const BASES: [&str; 2] = [
    "debian:bookworm-slim@sha256:c67e92c8099ba22853ab4cfda7cfb494d253d6012ca82dee98ba8976772af018",
    "alpine:3.22@sha256:9db2934886712d877c932e07249c75a59e6ca27adfbccc05261987a17bef2d63",
];

const LOADER_ERRORS: [&str; 4] = [
    "not found",
    "No such file",
    "error while loading",
    "cannot execute",
];

/// Why the end of a binary is not its own configuration error, or `None` when it is.
fn verdict(code: Option<i32>, out: &str, want: i32, message: &str) -> Option<String> {
    if !out.contains("uid=10001") {
        return Some(format!("did not run as uid 10001: {out}"));
    }
    if code != Some(want) {
        return Some(format!(
            "exited {}, expected {want}: {out}",
            code.unwrap_or(-1)
        ));
    }
    if LOADER_ERRORS.iter().any(|e| out.contains(e)) {
        return Some(format!(
            "ended on a loader error, not the configuration check: {out}"
        ));
    }
    (!out.contains(message)).then(|| format!("exited {want} but did not say '{message}': {out}"))
}

/// Runs the binary alone in the base image. The uid is read inside the container: passing `--user` proves only what the
/// flag says.
fn run_in(base: &str, binary: &str, file: &Path) -> Result<crate::util::Captured> {
    Cmd::new("timeout")
        .args(["20", "docker", "run", "--rm", "--user", "10001:10001"])
        .args(["--network", "none", "--mount"])
        .arg(format!(
            "type=bind,src={},dst=/bin/{binary},readonly",
            file.display()
        ))
        .args(["--entrypoint", "/bin/sh", base, "-c"])
        .arg(r#"uid=$(id -u) || exit 97; echo "uid=$uid"; test "$uid" = 10001 || exit 99; exec "/bin/$0""#)
        .arg(binary)
        .capture()
}

pub fn run(image: &str) -> Result<()> {
    let mut report = Report::default();
    let work = TempDir::new("static-smoke")?;
    let names = BINARIES.map(|(name, ..)| name);
    copy_binaries(image, &names, work.path())?;

    // The image's own user: the deployment starts it without `--user`.
    let user = docker(["image", "inspect", "--format", "{{.Config.User}}", image])?;
    report.check(
        ["10001", "10001:10001"].contains(&user.as_str()),
        format!("the image runs as uid 10001 (USER {user})"),
        format!("the image's default user is '{user}', expected 10001"),
    );

    for name in names {
        let file = work.path().join(name);
        let (linked, what) = is_static(&file)?;
        report.check(
            linked,
            format!("{name}: {what}"),
            format!("{name} is not static: {what}"),
        );
        // Nothing else in the tree depends on mimalloc, so a binary without `#[global_allocator]` does not link it.
        let bytes = std::fs::read(&file).with_context(|| format!("read {}", file.display()))?;
        report.check(
            bytes.windows(8).any(|w| w == b"mimalloc"),
            format!("{name} carries mimalloc"),
            format!("{name} does not carry mimalloc (its global allocator)"),
        );
    }

    for base in BASES {
        docker(["pull", "-q", base])?;
        for (name, want, message) in BINARIES {
            let out = run_in(base, name, &work.path().join(name))?;
            match verdict(out.code, &out.combined(), want, message) {
                None => report.ok(format!("{name} in {base}: exit {want}, {message}")),
                Some(why) => report.bad(format!("{name} in {base} {why}")),
            }
        }
    }
    report.verdict("static smoke")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_binary_s_own_error_is_accepted() {
        let good = "uid=10001\nerror: ADAM_AGENT_DIR is required\n";
        let ask = |code, out: &str| verdict(Some(code), out, 78, "ADAM_AGENT_DIR is required");
        assert_eq!(ask(78, good), None);
        assert!(ask(0, good).unwrap().contains("exited 0"));
        assert!(
            ask(78, "ADAM_AGENT_DIR is required")
                .unwrap()
                .contains("uid")
        );
        assert!(
            ask(78, "uid=10001\n/bin/adam-agent: not found")
                .unwrap()
                .contains("loader")
        );
        assert!(ask(78, "uid=10001\nother").unwrap().contains("did not say"));
        assert!(verdict(None, good, 78, "x").unwrap().contains("exited -1"));
    }
}
