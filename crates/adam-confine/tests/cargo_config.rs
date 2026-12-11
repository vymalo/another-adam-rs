//! A person's `~/.cargo/config.toml` in the sandbox (ADR 0116): `cargo build` works without the person
//! changing anything. A config that points `build.build-dir` or `build.target-dir` outside the project, names
//! a `rustc-wrapper` (sccache) or a linker the sandbox hides, would otherwise make a build fail where
//! nothing can be written or run; the sandbox gives cargo environment overrides (which win over the
//! config) that land inside the project, and only when the config points outside it.
//!
//! Every test runs in a temporary home with its own `~/.cargo/config.toml`; the real toolchain is read-only.
//! With `ADAM_TEST_REQUIRE_SANDBOX` set a machine that cannot make the sandbox fails these tests; without
//! it they say so and stop. Nothing here tries to get out of the sandbox.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use adam_confine::{Sandbox, SandboxPolicy};
use adam_workspace::{Confine, ProcessLimits};
use tokio::process::Command;

const HELPER: &str = env!("CARGO_BIN_EXE_adam-sandbox-exec");

fn required() -> bool {
    std::env::var("ADAM_TEST_REQUIRE_SANDBOX").is_ok_and(|v| !v.is_empty())
}

/// The sysroot of the toolchain the tests build with, read-only in the sandbox; `None` without one.
fn sysroot() -> Option<PathBuf> {
    let out = std::process::Command::new("rustc")
        .args(["--print", "sysroot"])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

struct Fx {
    base: tempfile::TempDir,
    sysroot: PathBuf,
}

impl Fx {
    fn new(person_config: &str) -> Option<Self> {
        let Some(sysroot) = sysroot() else {
            assert!(!required(), "no rustc here");
            eprintln!("SKIPPED: no rustc");
            return None;
        };
        let base = tempfile::Builder::new()
            .prefix("adam-cargo")
            .tempdir()
            .unwrap();
        for d in ["home/.cargo", "work/src", "troot", "other"] {
            std::fs::create_dir_all(base.path().join(d)).unwrap();
        }
        std::fs::write(base.path().join("home/.cargo/config.toml"), person_config).unwrap();
        std::fs::write(
            base.path().join("work/Cargo.toml"),
            "[package]\nname=\"p\"\nversion=\"0.1.0\"\nedition=\"2021\"\n",
        )
        .unwrap();
        std::fs::write(
            base.path().join("work/src/main.rs"),
            "fn main(){println!(\"BUILT\");}\n",
        )
        .unwrap();
        Some(Self { base, sysroot })
    }

    fn p(&self, rel: &str) -> PathBuf {
        self.base.path().join(rel)
    }

    fn work(&self) -> PathBuf {
        self.p("work")
    }

    fn sandbox(&self) -> Option<Arc<Sandbox>> {
        let policy = SandboxPolicy::new(self.work(), self.p("troot"))
            .with_home(self.p("home"))
            .with_helper(HELPER)
            .reading(&self.sysroot);
        let sb = adam_confine::sandbox_best_effort(policy);
        let got = sb.isolation();
        if got.is_full() {
            return Some(sb);
        }
        assert!(
            !required(),
            "ADAM_TEST_REQUIRE_SANDBOX is set but the full sandbox is not available here: {got}"
        );
        eprintln!("SKIPPED: the full sandbox is not available here: {got}");
        None
    }

    /// `cargo <args>` in the project, in the sandbox, as the agent would run it: no environment of its own.
    async fn cargo(&self, sb: &Sandbox, args: &str) -> (bool, String) {
        let cargo = self.sysroot.join("bin/cargo");
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(format!("{} {args} 2>&1", cargo.display()))
            .current_dir(self.work())
            .env("RUSTC", self.sysroot.join("bin/rustc"));
        let confined = sb.confine(&mut cmd, &ProcessLimits::new()).unwrap();
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let out = tokio::time::timeout(std::time::Duration::from_secs(120), cmd.output())
            .await
            .expect("in time")
            .unwrap();
        confined.stop().await;
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    }
}

fn ls(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn host_triple() -> String {
    let out = std::process::Command::new("rustc")
        .arg("-vV")
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix("host: ").map(str::to_owned))
        .unwrap()
}

/// The built program runs, which proves the build finished where the project can read it.
async fn built(fx: &Fx, sb: &Sandbox, args: &str) -> String {
    let (ok, out) = fx.cargo(sb, args).await;
    assert!(ok, "cargo {args} failed in the sandbox:\n{out}");
    out
}

/// The owner's case: the person's `~/.cargo/config.toml` names a build folder on another drive, with a template
/// that makes one folder per project. The sandbox lets a command write the project and nothing else, so cargo
/// stopped at `target/CACHEDIR.TAG` ("failed to create directory ...: Permission denied").
#[tokio::test]
async fn a_build_dir_the_person_keeps_outside_the_project_does_not_stop_cargo() {
    let Some(fx) = Fx::new("") else { return };
    let outside = fx.p("other");
    std::fs::write(
        fx.p("home/.cargo/config.toml"),
        format!(
            "[build]\nbuild-dir = \"{}/{{workspace-path-hash}}\"\n",
            outside.display()
        ),
    )
    .unwrap();
    let Some(sb) = fx.sandbox() else { return };
    built(&fx, &sb, "build").await;
    assert!(
        fx.work().join("target/debug/p").is_file(),
        "the program is built in the project"
    );
    assert!(
        fx.work().join("target/build").is_dir(),
        "the build folder is inside the project"
    );
    assert_eq!(
        ls(&outside),
        Vec::<String>::new(),
        "nothing was written where the person keeps it"
    );
}

#[tokio::test]
async fn a_target_dir_and_a_build_dir_both_outside_the_project_do_not_stop_cargo() {
    let Some(fx) = Fx::new("") else { return };
    let outside = fx.p("other");
    std::fs::write(
        fx.p("home/.cargo/config.toml"),
        format!(
            "[build]\ntarget-dir = \"{0}/t\"\nbuild-dir = \"{0}/b\"\n",
            outside.display()
        ),
    )
    .unwrap();
    let Some(sb) = fx.sandbox() else { return };
    built(&fx, &sb, "build").await;
    assert!(fx.work().join("target/debug/p").is_file());
    assert_eq!(ls(&outside), Vec::<String>::new());
}

/// A project's own configuration inside the project still wins, where it points inside.
#[tokio::test]
async fn the_projects_own_config_inside_it_still_wins() {
    let Some(fx) = Fx::new("") else { return };
    let outside = fx.p("other");
    std::fs::write(
        fx.p("home/.cargo/config.toml"),
        format!(
            "[build]\ntarget-dir = \"{0}/t\"\nbuild-dir = \"{0}/b\"\n",
            outside.display()
        ),
    )
    .unwrap();
    std::fs::create_dir_all(fx.work().join(".cargo")).unwrap();
    std::fs::write(
        fx.work().join(".cargo/config.toml"),
        "[build]\ntarget-dir = \"out\"\nbuild-dir = \"out/mid\"\n",
    )
    .unwrap();
    let Some(sb) = fx.sandbox() else { return };
    built(&fx, &sb, "build").await;
    assert!(
        fx.work().join("out/debug/p").is_file(),
        "the project's own folder is used"
    );
    assert!(fx.work().join("out/mid").is_dir());
    assert!(
        !fx.work().join("target").exists(),
        "the sandbox's default was not imposed"
    );
    assert_eq!(ls(&outside), Vec::<String>::new());
}

/// A person's config with nothing outside the project is left alone: the default `target/` and no sandbox variable.
#[tokio::test]
async fn a_config_that_points_nowhere_is_left_alone() {
    let Some(fx) = Fx::new("[term]\nquiet = false\n") else {
        return;
    };
    let Some(sb) = fx.sandbox() else { return };
    built(&fx, &sb, "build").await;
    assert!(fx.work().join("target/debug/p").is_file());
    assert!(
        !fx.work().join("target/build").exists(),
        "no build folder of the sandbox's: {:?}",
        ls(&fx.work().join("target"))
    );
}

/// `sccache` is the person's compiler cache: it needs a cache folder and a socket the sandbox does not give, so
/// cargo is told to run `rustc` itself. (No `sccache` is needed on the machine: cargo fails the same way when the
/// program is not there, and that is what the override mends.)
#[tokio::test]
async fn a_compiler_cache_in_the_persons_config_does_not_stop_cargo() {
    let Some(fx) = Fx::new("[build]\nrustc-wrapper = \"sccache\"\n") else {
        return;
    };
    let Some(sb) = fx.sandbox() else { return };
    built(&fx, &sb, "build").await;
    assert!(fx.work().join("target/debug/p").is_file());
}

/// A linker at a path the sandbox hides is not found; cargo is given the system's `cc`.
#[tokio::test]
async fn a_linker_the_sandbox_hides_does_not_stop_cargo() {
    let Some(fx) = Fx::new("") else { return };
    let hidden = fx.p("other/bin/fancy-ld");
    std::fs::create_dir_all(hidden.parent().unwrap()).unwrap();
    std::fs::write(&hidden, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::write(
        fx.p("home/.cargo/config.toml"),
        format!(
            "[target.{}]\nlinker = \"{}\"\n",
            host_triple(),
            hidden.display()
        ),
    )
    .unwrap();
    let Some(sb) = fx.sandbox() else { return };
    built(&fx, &sb, "build").await;
    assert!(fx.work().join("target/debug/p").is_file());
}

/// With the network off a crate that is not in the cache cannot be fetched: cargo says so at once, in words that
/// name the offline mode, and `network_off_note` is what the host gives the model besides.
#[tokio::test]
async fn a_crate_that_is_not_in_the_cache_says_at_once_that_the_network_is_off() {
    let Some(fx) = Fx::new("") else { return };
    std::fs::write(
        fx.work().join("Cargo.toml"),
        "[package]\nname=\"p\"\nversion=\"0.1.0\"\nedition=\"2021\"\n[dependencies]\nlibc = \"0.2\"\n",
    )
    .unwrap();
    let Some(sb) = fx.sandbox() else { return };
    let started = std::time::Instant::now();
    let (ok, out) = fx.cargo(&sb, "build").await;
    assert!(
        !ok,
        "a crate nobody has cached cannot be built without the network:\n{out}"
    );
    assert!(out.contains("offline"), "cargo says it is offline: {out}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(20),
        "no download was retried: {:?}",
        started.elapsed()
    );
    let note = adam_confine::network_off_note(&out)
        .unwrap_or_else(|| panic!("the host can tell the model; cargo said:\n{out}"));
    assert!(note.contains("network is off"), "{note}");
}

#[test]
fn the_note_about_the_network_is_for_a_download_that_failed_and_nothing_else() {
    for said in [
        "error: failed to download from `https://index.crates.io/config.json`\nCaused by: Could not resolve host: index.crates.io",
        "npm ERR! code ENOTFOUND\nnpm ERR! errno ENOTFOUND",
        "fatal: unable to access 'https://x/y.git/': Could not resolve host: x",
        "ERROR: Could not find a version ... Temporary failure in name resolution",
        "note: offline mode (via `--offline`) can sometimes cause surprising resolution failures",
        "connect: Network is unreachable",
    ] {
        assert!(adam_confine::network_off_note(said).is_some(), "{said}");
    }
    for said in [
        "BUILT",
        "error[E0308]: mismatched types",
        "test result: ok. 3 passed",
        "the offline-first design is documented",
    ] {
        assert!(adam_confine::network_off_note(said).is_none(), "{said}");
    }
}
