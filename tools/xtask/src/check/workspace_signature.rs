//! The workspace image the coder pins must be signed by the workflow that built it. A pin of an
//! unsigned image is a pull the cluster would accept and nothing could trace.
//!
//! The digest is read from `deploy/coder/values.yaml` (`workspace.image`), the one place that holds
//! it; it is not repeated here. The tag of `docker/coder/Dockerfile` (`ARG WORKSPACE_TAG`) must be the
//! values file's tag: the two move together. Then `cosign verify` runs on `repository@digest` with the
//! keyless identity of the signing workflow. Needs cosign 2 or later on `PATH` and network access to
//! ghcr.io and the Sigstore public good instance.

use anyhow::{Result, bail};
use regex::Regex;

use crate::util::{Cmd, read, which};

const REPOSITORY: &str = "ghcr.io/vymalo/another-agentic-images/workspace";
const IDENTITY: &str = "https://github.com/vymalo/another-agentic-images/.github/workflows/workspace.yml@refs/heads/main";
const ISSUER: &str = "https://token.actions.githubusercontent.com";

/// The `field:` of the image block whose `repository:` is the workspace image.
pub fn read_field(values: &str, field: &str) -> Option<String> {
    let mut in_block = false;
    for line in values.lines() {
        let mut parts = line.split_whitespace();
        let (Some(first), second) = (parts.next(), parts.next()) else {
            continue;
        };
        if first == "repository:" {
            in_block = second == Some(REPOSITORY);
        } else if in_block && first == format!("{field}:") {
            return Some(second.unwrap_or("").to_string());
        }
    }
    None
}

/// The tag and digest to verify, or why they are wrong.
pub fn pinned(
    values: &str,
    dockerfile: &str,
    values_name: &str,
    docker_name: &str,
) -> Result<(String, String), String> {
    let tag = read_field(values, "tag").unwrap_or_default();
    let digest = read_field(values, "digest").unwrap_or_default();
    if tag.is_empty() {
        return Err(format!("no tag for {REPOSITORY} in {values_name}"));
    }
    if !Regex::new(r"^sha256:.{64}$")
        .expect("fixed")
        .is_match(&digest)
    {
        return Err(format!(
            "no sha256 digest for {REPOSITORY} in {values_name} (got '{digest}')"
        ));
    }
    let docker_tag = dockerfile
        .lines()
        .find_map(|l| l.strip_prefix("ARG WORKSPACE_TAG="))
        .unwrap_or("");
    if docker_tag != tag {
        return Err(format!(
            "WORKSPACE_TAG in {docker_name} is '{docker_tag}' but {values_name} pins '{tag}': move both together."
        ));
    }
    Ok((tag, digest))
}

pub fn run(values: Option<String>, dockerfile: Option<String>) -> Result<()> {
    let values_path = values.unwrap_or_else(|| "deploy/coder/values.yaml".into());
    let docker_path = dockerfile.unwrap_or_else(|| "docker/coder/Dockerfile".into());
    if !which("cosign") {
        bail!("cosign is not installed.");
    }
    let (tag, digest) = match pinned(
        &read(&values_path)?,
        &read(&docker_path)?,
        &values_path,
        &docker_path,
    ) {
        Ok(p) => p,
        Err(m) => bail!("{m}"),
    };
    println!("verifying {REPOSITORY}:{tag}@{digest}");
    Cmd::new("cosign")
        .args([
            "verify",
            "--certificate-identity",
            IDENTITY,
            "--certificate-oidc-issuer",
            ISSUER,
            &format!("{REPOSITORY}@{digest}"),
        ])
        .run_quiet()?;
    println!("signed by {IDENTITY}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(tag: &str, digest: &str) -> String {
        format!(
            "workspace:\n  image:\n    repository: {REPOSITORY}\n    tag: {tag}\n    digest: {digest}\nother:\n  image:\n    repository: x\n    tag: nope\n"
        )
    }

    const D: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn the_fields_come_from_the_workspace_block_only() {
        let v = values("v1", D);
        assert_eq!(read_field(&v, "tag").as_deref(), Some("v1"));
        assert_eq!(read_field(&v, "digest").as_deref(), Some(D));
    }

    #[test]
    fn a_matching_pin_is_returned() {
        let r = pinned(
            &values("v1", D),
            "FROM x\nARG WORKSPACE_TAG=v1\n",
            "v.yaml",
            "Dockerfile",
        );
        assert_eq!(r, Ok(("v1".to_string(), D.to_string())));
    }

    #[test]
    fn a_missing_tag_a_bad_digest_and_a_moved_tag_fail() {
        let none = pinned("a: b\n", "", "v.yaml", "D");
        assert_eq!(none, Err(format!("no tag for {REPOSITORY} in v.yaml")));
        let bad = pinned(&values("v1", "sha256:short"), "", "v.yaml", "D");
        assert!(bad.unwrap_err().contains("no sha256 digest"));
        let moved = pinned(&values("v2", D), "ARG WORKSPACE_TAG=v1\n", "v.yaml", "D");
        assert_eq!(
            moved,
            Err("WORKSPACE_TAG in D is 'v1' but v.yaml pins 'v2': move both together.".to_string())
        );
    }
}
