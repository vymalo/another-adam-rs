//! The `adam.yaml` the chart renders is a file the binary accepts (ADR 0099, slice C4).
//!
//! It renders the chart in the shapes below, takes the `adam.yaml` of each workload's ConfigMap and runs `adam-agent
//! config check` (profile coder) on it in the built image, with the file where the pod mounts it
//! (`/etc/adam/adam.yaml`, found without `--config`), the per-pod variables the pod has, and a dummy value for each
//! `${VAR}` the file names. `config check` is the binary's own start-up validation without serving: exit 0, or 78 with
//! every problem.
//!
//! `ADAM_CHECK_BIN=<path to adam-agent>` checks with a local binary instead of an image: it reads the file through
//! `--config`. The dummy values are fake and say so; nothing here is a credential.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use regex::Regex;

use super::goldens::DATABASE_POOL;
use super::render_check::{Chart, Pod, Render};
use super::values::{CHART, Values, run_pods, tagged};
use crate::util::{Cmd, TempDir, read};

/// What the pod tells its container beside the settings.
const POD_ENV: [(&str, &str); 4] = [
    ("ADAM_PROFILE", "coder"),
    ("WORKER_ID", "coder-0"),
    ("RUN_POD_NAMESPACE", "coder-ns"),
    ("RUN_POD_INSTANCE", "coder"),
];

struct Case {
    name: &'static str,
    values: Values,
    /// The pods whose file is checked, with the role each has.
    pods: &'static [(Pod, &'static str)],
}

fn cases() -> Result<Vec<Case>> {
    let all: &[(Pod, &str)] = &[(Pod::Worker, "all")];
    let case = |name, values, pods| Case { name, values, pods };
    Ok(vec![
        case("default", tagged(), all),
        case(
            "split",
            tagged()
                .set("topology=split")
                .set("a2a.push.allowedUrls={hooks.example.com}")
                .set("a2a.cardSigning.secretName=coder-card-key"),
            &[(Pod::Worker, "worker"), (Pod::Front, "control-plane")],
        ),
        case(
            "control-plane",
            tagged().set("config.role=control-plane"),
            &[(Pod::Worker, "control-plane")],
        ),
        case(
            "run-pods",
            run_pods().set("cache.allowedClaims={shared-cache}"),
            all,
        ),
        case("database-pool", tagged().sets(&DATABASE_POOL), all),
        case(
            "reasoning",
            tagged()
                .json(r#"config.modelExtraBody={"reasoning_effort":"medium"}"#)
                .set("config.modelWire=chat")
                .set("config.modelEchoReasoning=reasoning_content")
                .set("config.maxProcesses=8")
                .set("config.commandMemoryMax=2GB"),
            all,
        ),
        case(
            "production",
            tagged().values(&read(&format!("{CHART}/examples/production.values.yaml"))?),
            all,
        ),
    ])
}

/// What the pattern finds in the text, once each, sorted.
fn found(pattern: &str, text: &str) -> Vec<String> {
    let re = Regex::new(pattern).expect("fixed");
    let mut all: Vec<String> = re.find_iter(text).map(|m| m.as_str().into()).collect();
    all.sort();
    all.dedup();
    all
}

/// The variables an `adam.yaml` names as `${VAR}`.
fn references(yaml: &str) -> Vec<String> {
    found(r"\$\{[A-Z0-9_]+\}", yaml)
        .iter()
        .map(|r| r[2..r.len() - 1].to_string())
        .collect()
}

/// The files the settings name. They must exist, as they do in the pod (a Secret, the run pod template, ...).
fn paths(yaml: &str) -> Vec<String> {
    let mut paths = found(r"/(var/run/secrets|etc/adam)[A-Za-z0-9_./-]*", yaml);
    paths.retain(|p| p != "/etc/adam/adam.yaml");
    paths
}

/// A fake value of the shape the setting needs.
fn dummy(var: &str) -> String {
    let database = "postgres://fake-user:fake-password@127.0.0.1:5432/fake";
    match var {
        "MODEL_BASE_URL" => "https://gateway.invalid/v1".into(),
        "DATABASE_URL" | "MEMORY_URL" => database.into(),
        "ADAM_DATABASE_DIRECT_URL" => format!("{database}-direct"),
        _ => format!("fake-{var}-not-a-secret"),
    }
}

/// Throwaway keys for the key files the settings name: the binary reads their shape (an App's key is RSA, a signing
/// key is ECDSA P-256 or Ed25519). Made here, used here, never a credential.
fn make_key(dir: &Path, name: &str, algorithm: &str, option: &str) -> Result<PathBuf> {
    let file = dir.join(name);
    let out = Cmd::new("openssl")
        .args(["genpkey", "-algorithm", algorithm, "-pkeyopt", option])
        .arg("-out")
        .arg(&file)
        .capture()?;
    if !out.success() {
        bail!("config-check: openssl: {}", out.stderr.trim());
    }
    Ok(file)
}

/// Writes a file any user can read and nobody writes: the container runs as a user of its own.
fn write_read_only(file: &Path, content: &[u8]) -> Result<()> {
    std::fs::write(file, content).with_context(|| format!("write {}", file.display()))?;
    crate::util::set_mode(file, 0o444)
}

/// The binary that is asked.
enum Binary<'a> {
    Local(String),
    Image(&'a str),
}

struct Checker<'a> {
    binary: Binary<'a>,
    work: TempDir,
    rsa: PathBuf,
    ec: PathBuf,
    /// Each file is made once under a name of its own, and never written again.
    files: usize,
}

impl Checker<'_> {
    fn new_file(&mut self, extension: &str, content: &[u8]) -> Result<PathBuf> {
        self.files += 1;
        let file = self
            .work
            .path()
            .join(format!("file{}{extension}", self.files));
        write_read_only(&file, content)?;
        Ok(file)
    }

    /// The command that checks the file as the pod of that role reads it.
    fn command(&mut self, yaml: &str, role: &str) -> Result<Cmd> {
        // A local binary reads the file under this name, and takes no other extension.
        let file = self.new_file(".yaml", yaml.as_bytes())?;
        let mut env: Vec<(String, String)> = POD_ENV
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        env.push(("ROLE".into(), role.into()));
        env.extend(references(yaml).into_iter().map(|v| {
            let value = dummy(&v);
            (v, value)
        }));
        let image = match &self.binary {
            Binary::Local(bin) => {
                let cmd = Cmd::new(bin)
                    .env_clear()
                    .env("PATH", std::env::var("PATH").unwrap_or_default())
                    .args(["config", "check", "--config"])
                    .arg(&file);
                return Ok(env.iter().fold(cmd, |c, (k, v)| c.env(k, v)));
            }
            Binary::Image(image) => image.to_string(),
        };
        let mut cmd = Cmd::new("docker").args(["run", "--rm"]);
        for (k, v) in &env {
            cmd = cmd.arg("-e").arg(format!("{k}={v}"));
        }
        for path in paths(yaml) {
            let content = if path.ends_with(".json") {
                b"{}".to_vec()
            } else if path.ends_with(".pem") {
                let app = path.contains("/github-app/");
                std::fs::read(if app { &self.rsa } else { &self.ec }).context("read a key")?
            } else {
                b"fake\n".to_vec()
            };
            let made = self.new_file("", &content)?;
            cmd = cmd.arg("-v").arg(format!("{}:{path}:ro", made.display()));
        }
        Ok(cmd
            .arg("-v")
            .arg(format!("{}:/etc/adam/adam.yaml:ro", file.display()))
            .arg(image)
            .args(["config", "check"]))
    }

    /// Whether the binary takes the file.
    fn check(&mut self, label: &str, yaml: &str, role: &str) -> Result<bool> {
        if yaml.is_empty() {
            println!("FAIL {label}: the chart renders no adam.yaml for it");
            return Ok(false);
        }
        let out = self.command(yaml, role)?.capture()?;
        let what = "adam-agent config check (profile coder) exits";
        if out.success() {
            println!(
                "ok   {label}: {what} 0 ({} lines, {} references)",
                yaml.lines().filter(|l| !l.is_empty()).count(),
                references(yaml).len()
            );
            return Ok(true);
        }
        println!("FAIL {label}: {what} {}", out.code.unwrap_or(-1));
        for line in out.combined().lines() {
            println!("     {line}");
        }
        Ok(false)
    }
}

pub fn run(image: Option<&str>) -> Result<()> {
    let local = std::env::var("ADAM_CHECK_BIN")
        .ok()
        .filter(|b| !b.is_empty());
    let binary = match (local, image) {
        (Some(bin), _) => Binary::Local(bin),
        (None, Some(image)) if !image.is_empty() => Binary::Image(image),
        _ => {
            eprintln!("usage: cargo xtask chart config-check IMAGE (or ADAM_CHECK_BIN=PATH)");
            std::process::exit(2);
        }
    };
    let work = TempDir::new("config-check")?;
    let mut checker = Checker {
        rsa: make_key(work.path(), "rsa.pem", "RSA", "rsa_keygen_bits:2048")?,
        ec: make_key(work.path(), "ec.pem", "EC", "ec_paramgen_curve:P-256")?,
        binary,
        work,
        files: 0,
    };
    let chart = Chart::load()?;
    let mut passed = true;
    for case in cases()? {
        let out = case.values.template()?;
        if !out.success() {
            bail!("config-check: {}: {}", case.name, out.stderr.trim());
        }
        let render = Render::new(&chart, out.stdout);
        for (pod, role) in case.pods {
            let label = match (pod, case.pods.len()) {
                (_, 1) => case.name.to_string(),
                (Pod::Worker, _) => format!("{} (the worker)", case.name),
                (Pod::Front, _) => format!("{} (the front)", case.name),
            };
            passed &= checker.check(&label, &render.adam_yaml(*pod), role)?;
        }
    }
    if !passed {
        bail!("config check: a rendered adam.yaml fails");
    }
    println!("config check: every rendered adam.yaml passes");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_references_and_the_files_of_a_file_are_found_once() {
        let yaml = "# /etc/adam/adam.yaml\na: ${B}\nb: ${A_1}\nc: ${B}\nkey: /var/run/secrets/x/k.pem\nt: \"/etc/adam/run-pod/pod.yaml\"\n";
        assert_eq!(references(yaml), ["A_1", "B"]);
        assert_eq!(
            paths(yaml),
            ["/etc/adam/run-pod/pod.yaml", "/var/run/secrets/x/k.pem"]
        );
    }

    #[test]
    fn a_dummy_has_the_shape_of_its_setting() {
        assert!(dummy("DATABASE_URL").starts_with("postgres://fake-user:"));
        assert!(dummy("ADAM_DATABASE_DIRECT_URL").ends_with("/fake-direct"));
        assert_eq!(dummy("GITHUB_TOKEN"), "fake-GITHUB_TOKEN-not-a-secret");
    }

    #[test]
    fn the_file_of_a_golden_is_checked_in_the_image_as_the_pod_mounts_it() {
        let work = TempDir::new("config-check").unwrap();
        let key = work.path().join("key.pem");
        std::fs::write(&key, "not a key").unwrap();
        let mut c = Checker {
            binary: Binary::Image("coder:dev"),
            rsa: key.clone(),
            ec: key,
            work,
            files: 0,
        };
        let chart = Chart::load().unwrap();
        let golden = read(&format!("{CHART}/tests/golden/a2a-split.yaml")).unwrap();
        let yaml = Render::new(&chart, golden).adam_yaml(Pod::Front);
        let line = c.command(&yaml, "control-plane").unwrap().line();
        assert!(
            line.starts_with("+ docker run --rm -e ADAM_PROFILE=coder"),
            "{line}"
        );
        assert!(line.contains("-e ROLE=control-plane"), "{line}");
        assert!(
            line.contains(":/var/run/secrets/card-signing/private-key.pem:ro"),
            "{line}"
        );
        assert!(
            line.ends_with(":/etc/adam/adam.yaml:ro coder:dev config check"),
            "{line}"
        );
    }

    #[test]
    fn a_binary_that_refuses_a_file_fails_the_check() {
        let work = TempDir::new("config-check").unwrap();
        let mut c = Checker {
            binary: Binary::Local("false".into()),
            rsa: PathBuf::new(),
            ec: PathBuf::new(),
            work,
            files: 0,
        };
        assert!(!c.check("x", "a: 1\n", "all").unwrap());
        assert!(!c.check("x", "", "all").unwrap(), "no file is a failure");
        c.binary = Binary::Local("true".into());
        assert!(c.check("x", "a: 1\n", "all").unwrap());
    }
}
