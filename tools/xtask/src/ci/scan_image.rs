//! The image scan CI runs: Trivy on a built image, before it is tagged or signed. A fixable HIGH or
//! CRITICAL finding fails it.
//!
//!   cargo xtask ci scan-image IMAGE.tar   an image saved with `docker save`
//!   cargo xtask ci scan-image REF         an image Trivy can pull anonymously, for example a published one
//!
//! Trivy is the pinned release binary, checked against the release's sha256, not a third-party
//! action. The table is printed and, on GitHub Actions, written to the job summary. The ignore list is
//! `.trivyignore` at the repository root: one CVE per line, each with its reason and an `exp:` date;
//! `cargo xtask check trivyignore` runs first, warns 30 days before an entry expires and fails on an
//! expired one. Change the pin here only: `coder.yml`, `agent.yml` and `release.yml` call this job.

use std::path::PathBuf;

use anyhow::{Result, bail};

use crate::check::trivyignore;
use crate::util::{Cmd, TempDir, curl_to, root, sha256_hex, which};

const TRIVY_VERSION: &str = "0.70.0";
// The sha256 of each archive, from the release's trivy_${TRIVY_VERSION}_checksums.txt.
const TRIVY_SHA256_AMD64: &str = "8b4376d5d6befe5c24d503f10ff136d9e0c49f9127a4279fd110b727929a5aa9";
const TRIVY_SHA256_ARM64: &str = "2f6bb988b553a1bbac6bdd1ce890f5e412439564e17522b88a4541b4f364fc8d";

/// The release asset and its sha256 for this machine, or `None` when there is no build for it.
fn asset(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    match (os, arch) {
        ("linux", "x86_64") => Some(("Linux-64bit", TRIVY_SHA256_AMD64)),
        ("linux", "aarch64") => Some(("Linux-ARM64", TRIVY_SHA256_ARM64)),
        _ => None,
    }
}

/// The arguments that name the image: `--input` for a tar file, the reference itself otherwise.
fn source_args(target: &str) -> Vec<String> {
    if target.ends_with(".tar") {
        vec!["--input".into(), target.into()]
    } else {
        vec![target.into()]
    }
}

fn basename(target: &str) -> &str {
    target.rsplit('/').next().unwrap_or(target)
}

/// The job summary: what the scan found, as the table in a code fence.
fn summary(target: &str, status: i32, report: &str) -> String {
    let result = if status == 0 {
        "None found.".to_string()
    } else {
        format!("The scan failed (exit {status}).")
    };
    format!(
        "### Trivy {TRIVY_VERSION}: fixable HIGH and CRITICAL vulnerabilities in {}\n\n{result}\n\n```text\n{report}```\n",
        basename(target)
    )
}

/// The trivy to run: the one on `PATH` when it is the pinned version, else the pinned release binary.
fn trivy() -> Result<String> {
    let have = which("trivy")
        && Cmd::new("trivy")
            .arg("--version")
            .output_quiet()
            .is_some_and(|v| v.lines().next() == Some(&format!("Version: {TRIVY_VERSION}")));
    if have {
        return Ok("trivy".into());
    }
    let Some((asset, sha)) = asset(std::env::consts::OS, std::env::consts::ARCH) else {
        bail!("Install Trivy {TRIVY_VERSION} (https://trivy.dev), or run this on Linux.");
    };
    if !which("curl") {
        bail!("curl is not installed.");
    }
    let base = std::env::var("RUNNER_TEMP")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var("TMPDIR").ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "/tmp".into());
    let dir = PathBuf::from(base).join(format!("trivy-{TRIVY_VERSION}"));
    std::fs::create_dir_all(&dir)?;
    println!("==> Install Trivy {TRIVY_VERSION}");
    let archive = dir.join("trivy.tar.gz");
    curl_to(
        &format!(
            "https://github.com/aquasecurity/trivy/releases/download/v{TRIVY_VERSION}/trivy_{TRIVY_VERSION}_{asset}.tar.gz"
        ),
        &archive,
    )?;
    let got = sha256_hex(&std::fs::read(&archive)?);
    if got != sha {
        bail!(
            "{}: the sha256 is {got}, the pin is {sha}",
            archive.display()
        );
    }
    println!("{}: OK", archive.display());
    Cmd::new("tar")
        .arg("-xzf")
        .arg(&archive)
        .arg("-C")
        .arg(&dir)
        .arg("trivy")
        .run()?;
    Ok(dir.join("trivy").to_string_lossy().into_owned())
}

pub fn run(target: &str) -> Result<()> {
    // The ignore list's expiry check: a `::warning` 30 days ahead, a failure once an entry has expired.
    trivyignore::run(None)?;
    let trivy = trivy()?;
    println!(
        "==> Trivy: fixable HIGH and CRITICAL vulnerabilities in {}",
        basename(target)
    );
    let tmp = TempDir::new("scan-image")?;
    let report = tmp.path().join("report");
    let status = Cmd::new(&trivy)
        .args([
            "image",
            "--skip-version-check",
            "--scanners",
            "vuln",
            "--ignore-unfixed",
            "--severity",
            "HIGH,CRITICAL",
            "--exit-code",
            "1",
            "--ignorefile",
        ])
        .arg(root().join(".trivyignore"))
        .args(["--format", "table", "--output"])
        .arg(&report)
        .args(source_args(target))
        .exit_code()?;
    let table = std::fs::read_to_string(&report).unwrap_or_default();
    print!("{table}");
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY").filter(|v| !v.is_empty()) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)?;
        f.write_all(summary(target, status, &table).as_bytes())?;
    }
    if status != 0 {
        std::process::exit(status);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_linux_has_a_pinned_build() {
        assert_eq!(
            asset("linux", "x86_64"),
            Some(("Linux-64bit", TRIVY_SHA256_AMD64))
        );
        assert_eq!(
            asset("linux", "aarch64"),
            Some(("Linux-ARM64", TRIVY_SHA256_ARM64))
        );
        assert_eq!(asset("macos", "aarch64"), None);
    }

    #[test]
    fn a_tar_is_an_input_and_a_reference_is_itself() {
        assert_eq!(
            source_args("/tmp/image.tar"),
            vec!["--input", "/tmp/image.tar"]
        );
        assert_eq!(source_args("ghcr.io/x/y:1"), vec!["ghcr.io/x/y:1"]);
    }

    #[test]
    fn the_summary_names_the_image_by_its_file_name() {
        let s = summary("/runner/tmp/image.tar", 1, "table\n");
        assert!(s.starts_with(
            "### Trivy 0.70.0: fixable HIGH and CRITICAL vulnerabilities in image.tar\n"
        ));
        assert!(s.contains("The scan failed (exit 1)."));
        assert!(s.ends_with("```text\ntable\n```\n"));
        assert!(summary("a.tar", 0, "").contains("None found."));
    }
}
