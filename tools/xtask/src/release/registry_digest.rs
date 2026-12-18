//! The digest a ghcr.io reference resolves to, read from the registry without pulling anything
//! (release.yml, ADR 0084: an image tag or a chart version that is already published is never
//! pushed over).
//!
//! `cargo xtask release registry-digest ghcr.io/<owner>/<name> <tag>`
//!
//! Exit 0 with the digest on stdout; 3 when the registry answers 404 (no such tag, or no such
//! package); 1 for anything else (a refusal, a 5xx, no answer), so a caller never pushes past a
//! question the registry did not answer; 2 for a reference that is not on ghcr.io. Credentials:
//! `GHCR_USER` and `GHCR_TOKEN` when both are set (read from the environment and handed to curl on its
//! standard input, never on a command line), anonymous otherwise.
//!
//! Needs curl.

use anyhow::Result;
use regex::Regex;

use crate::util::{Cmd, TempDir};

const ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.docker.distribution.manifest.v2+json";

/// What the registry's answer to the manifest request means.
#[derive(Debug, PartialEq)]
enum Outcome {
    Digest(String),
    NotFound,
    /// A message for standard error; the exit code is 1.
    Failed(String),
}

/// `OWNER/NAME` of a `ghcr.io/OWNER/NAME` reference.
fn repo_of(reference: &str) -> Option<&str> {
    reference.strip_prefix("ghcr.io/").filter(|r| !r.is_empty())
}

/// The token of the registry's answer. A package that does not exist gets none (`null`, verified
/// 2026-11-27 anonymously): nothing to read.
fn token_of(answer: &str) -> Option<String> {
    let json: serde_json::Value = serde_json::from_str(answer).ok()?;
    json["token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// A curl config line that sets one option; a value's quote or backslash is escaped.
fn config_line(option: &str, value: &str) -> String {
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("{option} = \"{escaped}\"\n")
}

/// The `Docker-Content-Digest` header of a response, in any letter case.
fn parse_digest(headers: &str) -> Option<String> {
    let re = Regex::new(r"(?im)^docker-content-digest: *(sha256:[0-9a-f]{64})\r?$").expect("fixed");
    re.captures(headers).map(|c| c[1].to_string())
}

fn outcome(code: &str, headers: &str, repo: &str, tag: &str) -> Outcome {
    match code {
        "200" => match parse_digest(headers) {
            Some(d) => Outcome::Digest(d),
            None => Outcome::Failed(format!(
                "registry-digest: {repo}:{tag} answered 200 with no digest"
            )),
        },
        "404" => Outcome::NotFound,
        other => Outcome::Failed(format!(
            "registry-digest: {repo}:{tag} answered HTTP {other}"
        )),
    }
}

fn fail(code: i32, message: &str) -> ! {
    if !message.is_empty() {
        eprintln!("{message}");
    }
    std::process::exit(code);
}

pub fn run(reference: &str, tag: &str) -> Result<()> {
    let Some(repo) = repo_of(reference) else {
        fail(
            2,
            &format!("registry-digest: '{reference}' is not on ghcr.io"),
        );
    };
    let scope = format!("https://ghcr.io/token?scope=repository:{repo}:pull");
    let creds = match (std::env::var("GHCR_USER"), std::env::var("GHCR_TOKEN")) {
        (Ok(u), Ok(t)) if !u.is_empty() && !t.is_empty() => Some(format!("{u}:{t}")),
        _ => None,
    };
    let mut token_cmd = Cmd::new("curl").arg("-sS");
    if let Some(user) = &creds {
        token_cmd = token_cmd
            .args(["--config", "-"])
            .stdin_text(config_line("user", user));
    }
    let answer = token_cmd.arg(&scope).capture()?;
    eprint!("{}", answer.stderr);
    if !answer.success() {
        fail(1, "");
    }
    let Some(token) = token_of(&answer.stdout) else {
        fail(
            3,
            &format!(
                "registry-digest: no token for {repo}: no such package (or none this caller may read)"
            ),
        );
    };

    let dir = TempDir::new("registry-digest")?;
    let headers_path = dir.path().join("headers");
    let manifest = format!("https://ghcr.io/v2/{repo}/manifests/{tag}");
    let reply = Cmd::new("curl")
        .args(["-sS", "--config", "-", "-o", "/dev/null", "-D"])
        .arg(&headers_path)
        .args(["-w", "%{http_code}", "-I", "-H"])
        .arg(format!("Accept: {ACCEPT}"))
        .arg(&manifest)
        .stdin_text(config_line(
            "header",
            &format!("Authorization: Bearer {token}"),
        ))
        .capture()?;
    eprint!("{}", reply.stderr);
    if !reply.success() {
        fail(1, "");
    }
    let headers = std::fs::read_to_string(&headers_path).unwrap_or_default();
    match outcome(reply.stdout.trim(), &headers, repo, tag) {
        Outcome::Digest(d) => {
            println!("{d}");
            Ok(())
        }
        Outcome::NotFound => fail(3, ""),
        Outcome::Failed(message) => fail(1, &message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn only_a_ghcr_reference_has_a_repository() {
        assert_eq!(repo_of("ghcr.io/acme/app/coder"), Some("acme/app/coder"));
        assert_eq!(repo_of("docker.io/acme/app"), None);
        assert_eq!(repo_of("ghcr.io"), None);
        assert_eq!(repo_of("xghcr.io/a/b"), None);
    }

    #[test]
    fn a_token_is_read_and_null_or_garbage_gives_none() {
        assert_eq!(token_of(r#"{"token":"abc"}"#), Some("abc".to_string()));
        assert_eq!(token_of(r#"{"token":null}"#), None);
        assert_eq!(token_of(r#"{"token":""}"#), None);
        assert_eq!(token_of(r#"{"errors":[]}"#), None);
        assert_eq!(token_of("not json"), None);
        assert_eq!(token_of(""), None);
    }

    #[test]
    fn a_config_line_quotes_its_value() {
        assert_eq!(config_line("user", "me:pw"), "user = \"me:pw\"\n");
        assert_eq!(
            config_line("header", "Authorization: Bearer t"),
            "header = \"Authorization: Bearer t\"\n"
        );
        assert_eq!(config_line("user", r#"a"b\c"#), "user = \"a\\\"b\\\\c\"\n");
    }

    #[test]
    fn the_digest_header_is_found_in_any_case_with_carriage_returns() {
        let headers = format!(
            "HTTP/2 200\r\ncontent-type: x\r\nDocker-Content-Digest: {DIGEST}\r\nother: 1\r\n"
        );
        assert_eq!(parse_digest(&headers), Some(DIGEST.to_string()));
        let lower = format!("docker-content-digest:{DIGEST}\n");
        assert_eq!(parse_digest(&lower), Some(DIGEST.to_string()));
        assert_eq!(parse_digest("HTTP/2 200\r\n"), None);
        // A digest that is not 64 hex characters is none.
        assert_eq!(parse_digest("docker-content-digest: sha256:abc\n"), None);
    }

    #[test]
    fn the_status_code_decides_the_outcome() {
        let ok = format!("docker-content-digest: {DIGEST}\r\n");
        assert_eq!(
            outcome("200", &ok, "a/b", "1"),
            Outcome::Digest(DIGEST.into())
        );
        assert_eq!(outcome("404", "", "a/b", "1"), Outcome::NotFound);
        assert_eq!(
            outcome("200", "HTTP/2 200\r\n", "a/b", "1"),
            Outcome::Failed("registry-digest: a/b:1 answered 200 with no digest".into())
        );
        assert_eq!(
            outcome("503", "", "a/b", "1"),
            Outcome::Failed("registry-digest: a/b:1 answered HTTP 503".into())
        );
        assert_eq!(
            outcome("", "", "a/b", "1"),
            Outcome::Failed("registry-digest: a/b:1 answered HTTP ".into())
        );
    }
}
