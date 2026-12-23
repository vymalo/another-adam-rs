//! The embedded feature set (ADR 0047 decision 2), checked.
//!
//! - `all` (the default): every split crate builds with its defaults off and with each feature
//!   alone, clippy `-D warnings` (without defaults, the library alone and then with its tests), and no
//!   dev-dependency turns its gate back on; then adam-engine's tree.
//! - `tree`: adam-engine's tree only.
//! - `self-test`: the tree check fails on a planted crate (axum, then rustls), and passes on a planted
//!   aws-lc-rs, which is allowed: it adds each to adam-engine's manifest in this working tree, expects
//!   a failure naming it, and puts the files back; and on a gate turned back on (adam-ui/thread-tools,
//!   adam-a2a-runtime/push, adam-engine/remote, adam-assembly/remote); and on the fixture taking adam
//!   with its defaults, which turns adam-assembly/remote on in its own tests.
//!
//! The forbidden crates: an HTTP server or client, the A2A SDK's server and client, a database driver,
//! the Kubernetes client, a TLS stack (the host has its own), the MCP client. `aws-lc-rs` and
//! `aws-lc-sys` are allowed (owner decision, 2026-12-15: ML-DSA on phones and in the engine); `ring`
//! is still forbidden.

use std::collections::BTreeSet;

use anyhow::{Result, bail};
use clap::ValueEnum;

use crate::util::{Cmd, FileGuard};

/// `mio` is not in it: tokio's process support needs it, and the tools (slice 6) run commands.
const FORBIDDEN: &[&str] = &[
    "axum",
    "hyper",
    "h2",
    "reqwest",
    "ureq",
    "curl",
    "curl-sys",
    "tower-http",
    "warp",
    "actix-web",
    "tonic",
    "tokio-tungstenite",
    "a2a-server-lf",
    "a2a-client-lf",
    "utoipa-swagger-ui",
    "sqlx",
    "sqlx-core",
    "tokio-postgres",
    "postgres",
    "mongodb",
    "rusqlite",
    "libsqlite3-sys",
    "diesel",
    "redis",
    "kube",
    "k8s-openapi",
    "rustls",
    "ring",
    "openssl",
    "openssl-sys",
    "native-tls",
    "rmcp",
];

/// (crate, feature): each crate is also built with no feature at all.
const SPLIT: [(&str, &str); 4] = [
    ("adam-a2a", "server"),
    ("adam-a2a-runtime", "push"),
    ("adam-ui", "thread-tools"),
    ("adam-assembly", "remote"),
];

/// The crates whose gate must stay off in their own builds. Not adam-a2a: its tests depend on
/// adam-a2a itself with `test-util` (and so its defaults), which turns `server` on there.
const OFF_IN_OWN_BUILDS: [(&str, &str); 3] = [
    ("adam-a2a-runtime", "push"),
    ("adam-ui", "thread-tools"),
    ("adam-assembly", "remote"),
];

const ENGINE_MANIFEST: &str = "crates/adam-engine/Cargo.toml";
const FIXTURE_MANIFEST: &str = "crates/adam-agent-fixture/Cargo.toml";
const LOCK: &str = "Cargo.lock";

#[derive(Clone, Copy, Default, ValueEnum)]
pub enum Mode {
    /// The features of every split crate, then adam-engine's tree
    #[default]
    All,
    /// adam-engine's tree only
    Tree,
    /// Plant a forbidden crate and a gate turned back on, and expect the check to fail
    SelfTest,
}

/// The crate names of a `cargo tree --prefix none` listing: the first word of each line.
fn crate_names(listing: &str) -> BTreeSet<String> {
    listing
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// The forbidden crates among `names`, in the order of `FORBIDDEN`.
fn forbidden_in(names: &BTreeSet<String>) -> Vec<&'static str> {
    FORBIDDEN
        .iter()
        .copied()
        .filter(|f| names.contains(*f))
        .collect()
}

/// Whether `feature` is in the default features of `krate`, by `cargo metadata`.
fn defaults_include(metadata: &serde_json::Value, krate: &str, feature: &str) -> bool {
    metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["name"] == krate)
        .filter_map(|p| p["features"]["default"].as_array())
        .any(|d| d.iter().any(|f| f == feature))
}

/// Whether `cargo tree -e features -i krate` shows `feature` on in `krate`.
fn leaks_gate(tree: &str, krate: &str, feature: &str) -> bool {
    tree.contains(&format!("{krate} feature \"{feature}\""))
}

/// `manifest` with `dep` as the line after `[dependencies]`, where a real one would be.
fn plant_dep(manifest: &str, dep: &str) -> String {
    let mut out = String::new();
    for line in manifest.lines() {
        out.push_str(line);
        out.push('\n');
        if line == "[dependencies]" {
            out.push_str(dep);
            out.push('\n');
        }
    }
    out
}

/// The fixture's manifest with `adam` taking its defaults back.
fn plant_default_leak(manifest: &str) -> String {
    let mut out = String::new();
    for line in manifest.lines() {
        if line == "adam = { workspace = true }" {
            out.push_str("adam = { workspace = true, features = [\"default\"] }");
        } else {
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

/// What `tree` found: the text to show, and whether a forbidden crate is in the tree.
struct Report {
    found: bool,
    text: String,
}

impl Report {
    fn emit(&self) {
        if self.found {
            eprint!("{}", self.text);
        } else {
            print!("{}", self.text);
        }
    }
}

fn tree_cmd(package: &str, extra: &[&str]) -> Cmd {
    // Every target, so a platform-only dependency (Windows, macOS) is seen from Linux too.
    Cmd::new("cargo").arg("tree").args(extra).args([
        "-p", package, "-e", "normal", "--target", "all", "--prefix", "none",
    ])
}

fn tree(package: &str, extra: &[&str]) -> Result<Report> {
    let listing = tree_cmd(package, extra).capture()?;
    if !listing.success() {
        bail!(
            "embedded-deps: cargo tree failed for {package}:\n{}",
            listing.stderr
        );
    }
    let names = crate_names(&listing.stdout);
    let mut text = String::new();
    let found = forbidden_in(&names);
    for krate in &found {
        text.push_str(&format!("embedded-deps: {package}'s tree holds {krate}:\n"));
        // The path to it, from the same tree (`|| true`: a failing `-i` only loses the path).
        let inverse = tree_cmd(package, extra).args(["-i", krate]).capture()?;
        text.push_str(&inverse.combined());
    }
    if found.is_empty() {
        text.push_str(&format!(
            "embedded-deps: {package}'s tree holds none of the forbidden crates\n"
        ));
    }
    Ok(Report {
        found: !found.is_empty(),
        text,
    })
}

/// Each gate is on by default: a server build must not change, and the tests that need a gate
/// (`required-features`) would be skipped, not failed, in a default build without it.
fn defaults() -> Result<()> {
    let out = Cmd::new("cargo")
        .args(["metadata", "--locked", "--no-deps", "--format-version", "1"])
        .capture()?;
    if !out.success() {
        bail!("embedded-deps: cargo metadata failed:\n{}", out.stderr);
    }
    let metadata: serde_json::Value = serde_json::from_str(&out.stdout)?;
    for (krate, feature) in SPLIT {
        if !defaults_include(&metadata, krate, feature) {
            bail!("embedded-deps: {krate}'s default features do not include {feature}");
        }
    }
    println!("embedded-deps: every gate is on by default");
    Ok(())
}

/// A crate's gate stays off in its own builds without defaults, its tests included: a
/// dev-dependency that depends back on it with its defaults (adam-assembly's fixture -> adam ->
/// adam-assembly) would turn the gate on, and the tests below would test a build no host gets.
/// `Some(message)` names the leak.
fn gates_stay_off() -> Result<Option<String>> {
    for (krate, feature) in OFF_IN_OWN_BUILDS {
        let out = Cmd::new("cargo")
            .args([
                "tree",
                "--locked",
                "-p",
                krate,
                "--no-default-features",
                "-e",
                "features",
                "-i",
                krate,
            ])
            .capture()?;
        if !out.success() {
            bail!(
                "embedded-deps: cargo tree failed for {krate}:\n{}",
                out.stderr
            );
        }
        if leaks_gate(&out.stdout, krate, feature) {
            return Ok(Some(format!(
                "embedded-deps: {krate}'s own build without defaults has {feature} on:\n{}\n",
                out.stdout
            )));
        }
    }
    Ok(None)
}

enum Step {
    Say(String),
    Run(Cmd),
}

fn split_steps(krate: &str, feature: &str) -> Vec<Step> {
    let c = || Cmd::new("cargo");
    vec![
        Step::Say(format!("embedded-deps: {krate}, no default feature")),
        // The library as a host builds it, first: `--all-targets` below adds the features its dev-dependencies ask for, which can
        // hide an item used without its gate (adam-a2a-runtime's tests take adam-a2a's `standard`, and so `server`).
        Step::Run(c().args([
            "clippy",
            "--locked",
            "-q",
            "-p",
            krate,
            "--no-default-features",
            "--",
            "-D",
            "warnings",
        ])),
        // Tests included: a test that needs the feature says so with `required-features`.
        Step::Run(c().args([
            "clippy",
            "--locked",
            "-q",
            "-p",
            krate,
            "--no-default-features",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ])),
        Step::Run(c().env("RUSTDOCFLAGS", "-D warnings").args([
            "doc",
            "--locked",
            "-q",
            "-p",
            krate,
            "--no-deps",
            "--no-default-features",
        ])),
        // Not the doctests: the crate docs show the server, and CI runs every doctest with the defaults.
        Step::Run(c().args([
            "test",
            "--locked",
            "-q",
            "-p",
            krate,
            "--no-default-features",
            "--lib",
            "--tests",
        ])),
        Step::Say(format!("embedded-deps: {krate}, only {feature}")),
        Step::Run(c().args([
            "clippy",
            "--locked",
            "-q",
            "-p",
            krate,
            "--no-default-features",
            "--features",
            feature,
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ])),
    ]
}

/// adam-assembly's doctests prove the remote API is gone without the feature (`compile_fail`), and
/// its other features each have a path of their own without `remote` (dev reload, MCP tools, and the
/// child sessions of local subagents that `adam-engine` turns on).
fn assembly_steps() -> Vec<Step> {
    let c = || Cmd::new("cargo");
    let mut steps = vec![
        Step::Say("embedded-deps: adam-assembly, doctests with no default feature".into()),
        Step::Run(c().args([
            "test",
            "--locked",
            "-q",
            "-p",
            "adam-assembly",
            "--no-default-features",
            "--doc",
        ])),
    ];
    for feature in ["dev", "mcp", "sessions"] {
        steps.push(Step::Say(format!(
            "embedded-deps: adam-assembly, only {feature} (no remote)"
        )));
        steps.push(Step::Run(c().args([
            "clippy",
            "--locked",
            "-q",
            "-p",
            "adam-assembly",
            "--no-default-features",
            "--features",
            feature,
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ])));
        steps.push(Step::Run(c().args([
            "test",
            "--locked",
            "-q",
            "-p",
            "adam-assembly",
            "--no-default-features",
            "--features",
            feature,
            "--lib",
            "--tests",
        ])));
    }
    steps.push(Step::Say("embedded-deps: adam-engine".into()));
    steps.push(Step::Run(c().args([
        "clippy",
        "--locked",
        "-q",
        "-p",
        "adam-engine",
        "--",
        "-D",
        "warnings",
    ])));
    steps
}

fn feature_steps() -> Vec<Step> {
    let mut steps = Vec::new();
    for (krate, feature) in SPLIT {
        steps.extend(split_steps(krate, feature));
    }
    steps.extend(assembly_steps());
    steps
}

fn features() -> Result<()> {
    defaults()?;
    if let Some(message) = gates_stay_off()? {
        eprint!("{message}");
        bail!("embedded-deps: a dependency turns a gate back on");
    }
    println!("embedded-deps: no dependency turns a gate back on in its crate's own builds");
    for step in feature_steps() {
        match step {
            Step::Say(s) => println!("{s}"),
            Step::Run(c) => c.run()?,
        }
    }
    Ok(())
}

fn engine_tree() -> Result<()> {
    let report = tree("adam-engine", &["--locked"])?;
    report.emit();
    if report.found {
        bail!("embedded-deps: adam-engine's tree holds a forbidden crate");
    }
    Ok(())
}

/// Plants `dep` under `[dependencies]` of adam-engine; `Err` when the plant did not land.
fn plant_engine_dep(engine: &FileGuard, dep: &str, name: &str) -> Result<()> {
    let planted = plant_dep(&engine.original(), dep);
    if !planted.lines().any(|l| l == dep) {
        bail!("embedded-deps self-test: could not plant {name}");
    }
    engine.write(&planted)
}

fn self_test() -> Result<()> {
    // Every file is put back when the guards drop, also on a failed step.
    let engine = FileGuard::new(ENGINE_MANIFEST)?;
    let fixture = FileGuard::new(FIXTURE_MANIFEST)?;
    let _lock = FileGuard::new(LOCK)?;
    for planted in ["axum", "rustls"] {
        plant_engine_dep(&engine, &format!("{planted}.workspace = true"), planted)?;
        let report = tree("adam-engine", &[])?;
        if !report.found {
            bail!("embedded-deps self-test: a planted {planted} was not found");
        }
        if !report.text.contains(&format!("holds {planted}")) {
            bail!(
                "embedded-deps self-test: the failure does not name {planted}: {}",
                report.text
            );
        }
        println!("embedded-deps self-test: a planted {planted} fails the check");
    }
    // `aws-lc-rs` is allowed (owner decision, 2026-12-15): planted, the check passes and its tree holds it.
    plant_engine_dep(&engine, "aws-lc-rs.workspace = true", "aws-lc-rs")?;
    if tree("adam-engine", &[])?.found {
        bail!("embedded-deps self-test: a planted aws-lc-rs fails the check, but it is allowed");
    }
    let listing = tree_cmd("adam-engine", &["--locked"]).capture()?;
    if !crate_names(&listing.stdout).contains("aws-lc-rs") {
        bail!("embedded-deps self-test: the planted aws-lc-rs is not in the tree");
    }
    println!("embedded-deps self-test: a planted aws-lc-rs passes the check");
    // A gate turned back on brings its crates back: the features are what keeps them out.
    engine.write(&engine.original())?;
    for (feature, krate) in [
        ("adam-ui/thread-tools", "rmcp"),
        ("adam-a2a-runtime/push", "axum"),
        ("adam-assembly/remote", "reqwest"),
        ("adam-engine/mcp", "rmcp"),
        ("remote", "reqwest"),
    ] {
        let report = tree("adam-engine", &["--features", feature])?;
        if !report.found {
            bail!("embedded-deps self-test: {feature} turned on was not found");
        }
        if !report.text.contains(&format!("holds {krate}")) {
            bail!(
                "embedded-deps self-test: {feature} did not bring {krate}: {}",
                report.text
            );
        }
        println!("embedded-deps self-test: {feature} turned on fails the check ({krate})");
    }
    // The leak `gates_stay_off` exists for: the fixture taking `adam` with its defaults turns
    // `adam-assembly/remote` on in adam-assembly's own tests. The workspace entry takes `adam`
    // without its defaults (#650), so the leak is a member asking for them back.
    let planted = plant_default_leak(&fixture.original());
    if planted == fixture.original() {
        bail!("embedded-deps self-test: could not plant the leak");
    }
    fixture.write(&planted)?;
    let Some(message) = gates_stay_off()? else {
        bail!("embedded-deps self-test: the fixture's leak was not found");
    };
    if !message.contains("adam-assembly's own build without defaults has remote on") {
        bail!(
            "embedded-deps self-test: the failure does not name adam-assembly's remote: {message}"
        );
    }
    fixture.write(&fixture.original())?;
    println!("embedded-deps self-test: a dependency that turns a gate back on fails the check");
    Ok(())
}

pub fn run(mode: Mode) -> Result<()> {
    match mode {
        Mode::All => {
            features()?;
            engine_tree()
        }
        Mode::Tree => engine_tree(),
        Mode::SelfTest => self_test(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn names_are_the_first_word_of_each_line_once() {
        let listing =
            "adam-engine v0.1.0 (/x)\nserde v1.0\nserde v1.0 (*)\n\ntokio v1 (proc-macro)\n";
        assert_eq!(
            crate_names(listing),
            set(&["adam-engine", "serde", "tokio"])
        );
    }

    #[test]
    fn forbidden_crates_are_found_by_whole_name_in_list_order() {
        let names = set(&[
            "rustls",
            "axum",
            "rustls-pemfile",
            "hyper-util",
            "aws-lc-rs",
            "aws-lc-sys",
        ]);
        assert_eq!(forbidden_in(&names), ["axum", "rustls"]);
        assert!(forbidden_in(&set(&["aws-lc-rs", "mio", "tokio"])).is_empty());
        assert_eq!(forbidden_in(&set(&["ring"])), ["ring"]);
    }

    #[test]
    fn a_default_feature_is_read_from_the_metadata() {
        let m: serde_json::Value = serde_json::from_str(
            r#"{"packages":[{"name":"adam-ui","features":{"default":["thread-tools","x"]}},{"name":"adam-a2a","features":{"default":[]}},{"name":"other","features":{}}]}"#,
        )
        .unwrap();
        assert!(defaults_include(&m, "adam-ui", "thread-tools"));
        assert!(!defaults_include(&m, "adam-ui", "remote"));
        assert!(!defaults_include(&m, "adam-a2a", "server"));
        assert!(!defaults_include(&m, "other", "server"));
        assert!(!defaults_include(&m, "missing", "server"));
    }

    #[test]
    fn a_gate_leaks_when_the_feature_node_is_in_the_inverse_tree() {
        let on = "adam-assembly v0.1.0 (/x)\n├── adam-assembly feature \"default\"\n└── adam-assembly feature \"remote\"\n";
        assert!(leaks_gate(on, "adam-assembly", "remote"));
        assert!(!leaks_gate(
            "adam-assembly v0.1.0 (/x)\n",
            "adam-assembly",
            "remote"
        ));
        // `remote` inside another name is not the feature.
        assert!(!leaks_gate(
            "adam-assembly feature \"remote-x\"\n",
            "adam-assembly",
            "remote"
        ));
    }

    #[test]
    fn a_planted_dependency_goes_right_after_the_dependencies_header() {
        let manifest = "[package]\nname = \"x\"\n\n[dependencies]\nserde.workspace = true\n\n[dev-dependencies]\n";
        let planted = plant_dep(manifest, "axum.workspace = true");
        assert_eq!(
            planted,
            "[package]\nname = \"x\"\n\n[dependencies]\naxum.workspace = true\nserde.workspace = true\n\n[dev-dependencies]\n"
        );
        // No header, no plant.
        assert_eq!(plant_dep("[package]\n", "a = 1"), "[package]\n");
    }

    #[test]
    fn the_leak_gives_adam_its_defaults_back() {
        let manifest =
            "[dependencies]\nadam = { workspace = true }\nother = { workspace = true }\n";
        let planted = plant_default_leak(manifest);
        assert!(planted.contains("adam = { workspace = true, features = [\"default\"] }\n"));
        assert!(planted.contains("other = { workspace = true }\n"));
        assert_eq!(plant_default_leak("nothing\n"), "nothing\n");
    }

    #[test]
    fn the_real_manifests_carry_what_the_plants_rewrite() {
        let engine = crate::util::read(ENGINE_MANIFEST).unwrap();
        assert!(engine.lines().any(|l| l == "[dependencies]"));
        let fixture = crate::util::read(FIXTURE_MANIFEST).unwrap();
        assert!(fixture.lines().any(|l| l == "adam = { workspace = true }"));
    }

    fn lines(steps: &[Step]) -> Vec<String> {
        steps
            .iter()
            .map(|s| match s {
                Step::Say(t) => t.clone(),
                Step::Run(c) => c.line(),
            })
            .collect()
    }

    #[test]
    fn a_split_crate_is_built_without_defaults_and_with_its_feature_alone() {
        assert_eq!(
            lines(&split_steps("adam-ui", "thread-tools")),
            [
                "embedded-deps: adam-ui, no default feature",
                "+ cargo clippy --locked -q -p adam-ui --no-default-features -- -D warnings",
                "+ cargo clippy --locked -q -p adam-ui --no-default-features --all-targets -- -D warnings",
                "+ cargo doc --locked -q -p adam-ui --no-deps --no-default-features",
                "+ cargo test --locked -q -p adam-ui --no-default-features --lib --tests",
                "embedded-deps: adam-ui, only thread-tools",
                "+ cargo clippy --locked -q -p adam-ui --no-default-features --features thread-tools --all-targets -- -D warnings",
            ]
        );
    }

    #[test]
    fn the_assembly_features_each_run_without_remote_and_the_engine_comes_last() {
        let l = lines(&assembly_steps());
        assert_eq!(l.len(), 2 + 3 * 3 + 2);
        assert!(l[1].ends_with("-p adam-assembly --no-default-features --doc"));
        assert_eq!(l[2], "embedded-deps: adam-assembly, only dev (no remote)");
        assert_eq!(
            l.last().unwrap(),
            "+ cargo clippy --locked -q -p adam-engine -- -D warnings"
        );
    }

    #[test]
    fn the_tree_command_reads_every_target_and_the_normal_edges() {
        assert_eq!(
            tree_cmd("adam-engine", &["--locked"]).line(),
            "+ cargo tree --locked -p adam-engine -e normal --target all --prefix none"
        );
        assert_eq!(
            tree_cmd("adam-engine", &["--features", "remote"]).line(),
            "+ cargo tree --features remote -p adam-engine -e normal --target all --prefix none"
        );
    }
}
