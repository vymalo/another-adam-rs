//! What is left of a job that is killed: nothing. The jobs run as processes, with stubs for node and docker on PATH.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const XTASK: &str = env!("CARGO_BIN_EXE_xtask");

/// A scratch directory of one test, with a `bin` for its stubs.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("xtask-test-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn stub(&self, name: &str, script: &str) {
        let path = self.file("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The dry run, enabled, with the stubs before the real programs.
    fn dry_run(&self) -> Command {
        let mut cmd = Command::new(XTASK);
        let path = format!("{}:/usr/bin:/bin", self.file("bin").display());
        cmd.args(["bench", "dry-run"])
            .env("PATH", path)
            .env("TMPDIR", &self.0)
            .env("BENCH_TEST_DOCKER", "1")
            .env_remove("BENCH_HOME")
            .stdin(Stdio::null());
        cmd
    }

    /// The directories the job made.
    fn homes(&self) -> usize {
        let all = std::fs::read_dir(&self.0).unwrap().flatten();
        all.filter(|e| e.file_name().to_string_lossy().starts_with("adam-bench-"))
            .count()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn until(what: &str, check: impl Fn() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(15), "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn kill(signal: &str, pid: &str) -> bool {
    let kill = ["-c", "kill \"$1\" \"$2\" 2>/dev/null", "sh", signal, pid];
    Command::new("sh").args(kill).status().unwrap().success()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .trim()
        .into()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into()
}

#[test]
fn the_dry_run_is_skipped_unless_enabled_and_a_required_one_is_not() {
    let run = |required: &str| {
        let mut cmd = Command::new(XTASK);
        cmd.args(["bench", "dry-run"])
            .env_remove("BENCH_TEST_DOCKER");
        cmd.env("BENCH_TEST_REQUIRE_DOCKER", required)
            .output()
            .unwrap()
    };
    let skipped = run("");
    assert!(skipped.status.success());
    assert!(
        String::from_utf8_lossy(&skipped.stdout).contains("skipped (BENCH_TEST_DOCKER is not 1)")
    );
    let required = run("1");
    assert!(!required.status.success() && stderr(&required).contains("needs BENCH_TEST_DOCKER=1"));
}

#[test]
fn the_dry_run_names_the_tool_that_is_missing() {
    let scratch = Scratch::new("missing");
    scratch.stub("node", "exit 0");
    let out = scratch
        .dry_run()
        .env("PATH", scratch.file("bin"))
        .output()
        .unwrap();
    assert!(!out.status.success() && stderr(&out).contains("docker is not installed"));
}

/// The doctor enforces the disk floor before anything is pulled.
#[test]
fn a_doctor_that_fails_keeps_the_harness_from_starting() {
    let scratch = Scratch::new("doctor");
    scratch.stub("docker", "exit 0");
    let marker = scratch.file("started");
    let started = marker.display();
    scratch.stub(
        "node",
        &format!(
            "case \"$2 $3\" in doctor*) exit 1;; 'dry-run --down') ;; *) touch '{started}';; esac"
        ),
    );
    let out = scratch.dry_run().output().unwrap();
    assert!(!out.status.success(), "{}", stderr(&out));
    assert!(!marker.exists());
    assert_eq!(scratch.homes(), 0);
}

#[test]
fn a_failed_harness_fails_the_job() {
    let scratch = Scratch::new("failed");
    scratch.stub("docker", "exit 0");
    scratch.stub("node", "[ \"$2 $3\" != 'dry-run --phase' ] || exit 3");
    let run = |phase: &[&str]| scratch.dry_run().args(phase).output().unwrap();
    assert!(run(&[]).status.success());
    let out = run(&["--phase", "grades"]);
    assert!(!out.status.success() && stderr(&out).contains("the dry run failed"));
}

/// A child that outlives a killed dry run rebuilds the self images under the next one, which then fails.
#[test]
fn a_killed_dry_run_leaves_no_process_no_stack_and_no_directory() {
    for signal in ["-TERM", "-KILL"] {
        let scratch = Scratch::new(signal);
        scratch.stub("docker", "exit 0");
        let [harness, child, down] = ["harness", "child", "down"].map(|n| scratch.file(n));
        scratch.stub(
            "node",
            &format!(
                "case \"$2 $3\" in\ndoctor*) ;;\n'dry-run --down') echo \"$BENCH_HOME\" > '{}';;\n*) echo $$ > '{}'\nsh -c 'echo $$ > \"{}\"; exec sleep 300' &\nwait;;\nesac",
                down.display(),
                harness.display(),
                child.display()
            ),
        );
        let mut job = scratch
            .dry_run()
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        until("the harness did not start", || {
            !read(&harness).is_empty() && !read(&child).is_empty()
        });
        let pids = [read(&harness), read(&child)];
        assert_eq!(scratch.homes(), 1);
        assert!(kill(signal, &job.id().to_string()));
        job.wait().unwrap();
        until(&format!("left behind: {pids:?}"), || {
            pids.iter().all(|p| !kill("-0", p))
        });
        until("the stack was not taken down", || !read(&down).is_empty());
        assert!(
            read(&down).contains("adam-bench-dryrun-"),
            "the stack's own BENCH_HOME"
        );
        until("the directory is still there", || scratch.homes() == 0);
    }
}
