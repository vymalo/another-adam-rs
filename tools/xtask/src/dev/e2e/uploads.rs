//! The outgoing direction of `uploads/v1`: the coder writes a file over its inline cap, `share_file` asks the thread
//! tools for a slot, the bytes go to the bucket, and the artifact names the upload with no bytes in it. One WireMock,
//! `mock-uploads`, is both the thread tools and the bucket.
//!
//! It starts the stack itself, because the coder reads the cap (`UPLOADS_INLINE_MAX_BYTES`, 1024 here) when it starts, and
//! WireMock reads its mappings when it starts.
//!
//! 1. The card lists `uploads/v1`.
//! 2. `[mock:upload]`, with `uploads/v1` and a `thread-tools/v1` grant activated, drives start_scratch, write_file and
//!    share_file. A shared file is delivery for scratch work, so the task ends COMPLETED.
//! 3. The artifact has one part with the upload's id, the file name and the media type, and no bytes.
//! 4. The thread tools were asked for a slot with the file's own size and SHA-256.
//! 5. The bucket saw one PUT, whose body is the file the model wrote, byte for byte.
//!
//! `UPLOADS_E2E_TAMPER=1` adds a byte to the expected text: the two comparisons must fail then.
//!
//! Variables: `CODER_URL` or `CODER_PORT` (8080), `CODER_TOKEN`, `MOCK_UPLOADS_PORT` (8087), `TIMEOUT` (120),
//! `UPLOADS_INLINE_MAX_BYTES`. It needs base64.

use anyhow::{Result, bail};
use serde_json::{Value, json};

use super::super::a2a::{
    Agent, COMPLETED, Events, check_extensions, check_state, fresh_id, message, text, uri,
};
use super::super::journal::{self, Journal};
use super::step;
use crate::afterwards::tail;
use crate::util::{Cmd, Report, TempDir, env_or, sha256_hex};

/// The grant's token, which the coder decodes and does not verify: `{"alg":"none"}` and `{"caller":"main","depth":0}`. A
/// message whose token cannot be read counts as an agent's, whose words name no repository.
const THREAD_TOKEN: &str = "eyJhbGciOiJub25lIn0.eyJjYWxsZXIiOiJtYWluIiwiZGVwdGgiOjB9.";

pub fn run(report: &mut Report) -> Result<()> {
    let expected = expected(env_or("UPLOADS_E2E_TAMPER", "") == "1");
    let cap = env_or("UPLOADS_INLINE_MAX_BYTES", "1024");
    step(&format!("the stack, with the cap at {cap} bytes"));
    start(&cap)?;

    step("the card");
    let coder = Agent::coder(120)?;
    check_extensions(report, &coder.card()?.json(), &[uri::UPLOADS]);

    step("the coder shares a file");
    let uploads = Journal::at("MOCK_UPLOADS_URL", "MOCK_UPLOADS_PORT", "8087")?;
    uploads.reset()?;
    let words = "[mock:upload] Build a short report and share it with me as a file.";
    let mut message = message("uploads-e2e", words);
    message["contextId"] = json!(fresh_id("uploads-ctx"));
    message["extensions"] = json!([uri::UPLOADS, uri::THREAD_TOOLS]);
    message["metadata"] = json!({
        uri::UPLOADS: {"maxBytes": 1_048_576, "ttlSecs": 300},
        uri::THREAD_TOOLS: {"url": "http://mock-uploads:8080/mcp", "token": THREAD_TOKEN,
            "expiresAt": "2099-01-01T00:00:00Z"},
    });
    let events = coder.say(report, &message)?;
    check_state(report, &events, COMPLETED);
    check_artifact(report, &events);

    let requests: Vec<_> = uploads
        .all()?
        .iter()
        .map(|r| r["request"].clone())
        .collect();
    check_slot(report, &requests, &expected);
    check_bucket(report, &requests, &expected)
}

/// The report the model writes, 40 numbered lines of 3,471 bytes in all.
fn expected(tampered: bool) -> Vec<u8> {
    let line = |i| {
        format!(
            "{i}: the coder shares this file by reference, and the bucket holds exactly these bytes.\n"
        )
    };
    let mut text: String = (1..=40).map(line).collect();
    if tampered {
        text.push('!');
    }
    text.into_bytes()
}

fn start(cap: &str) -> Result<()> {
    let services = [
        "mock-openai",
        "mock-uploads",
        "postgres",
        "mock-github",
        "mock-github-mcp",
        "git-server",
        "coder",
    ];
    let out = Cmd::new("docker")
        .args([
            "compose",
            "--profile",
            "app",
            "up",
            "-d",
            "--wait",
            "--force-recreate",
        ])
        .args(services)
        .env("UPLOADS_INLINE_MAX_BYTES", cap)
        .capture()?;
    if !out.success() {
        bail!("the stack did not come up: {}", tail(&out.stderr, 2000));
    }
    Ok(())
}

/// One part names the upload, beside the file's name and type. No bytes are in it.
fn check_artifact(report: &mut Report, events: &Events) {
    let parts = events
        .artifacts()
        .filter_map(|a| a["parts"].as_array())
        .flatten();
    let named: Vec<_> = parts
        .filter(|p| p["metadata"][uri::UPLOADS]["uploadId"].is_string())
        .collect();
    let [part] = named[..] else {
        report.bad(format!("{} parts name an upload, want 1", named.len()));
        return;
    };
    let id = &part["metadata"][uri::UPLOADS]["uploadId"];
    report.check(
        id == "up_e2e_0001",
        "one part of an artifact names the upload up_e2e_0001",
        format!("the artifact names the upload {id}, want up_e2e_0001"),
    );
    let (name, kind) = (&part["filename"], &part["mediaType"]);
    report.check(
        name == "report.md" && kind == "text/markdown",
        "the artifact is report.md, text/markdown",
        format!("the artifact is {name}, {kind}"),
    );
    let bytes = ["file", "raw", "url", "text"]
        .into_iter()
        .find(|m| part.get(m).is_some());
    report.check(
        part["data"] == json!({}) && bytes.is_none(),
        "the artifact carries no bytes",
        format!(
            "the artifact carries bytes: data {}, member {bytes:?}",
            part["data"]
        ),
    );
}

/// `request_upload` said the size and the hash of the file.
fn check_slot(report: &mut Report, requests: &[Value], expected: &[u8]) {
    let bodies = requests
        .iter()
        .filter(|r| r["method"] == "POST")
        .map(journal::body);
    let asked: Vec<_> = bodies
        .filter(|b| b["params"]["name"] == "request_upload")
        .collect();
    let want = json!([expected.len(), sha256_hex(expected)]);
    let got = asked.last().map(|b| &b["params"]["arguments"]);
    let got = got.map(|a| json!([a["size"], a["sha256"]]));
    report.check(
        got.as_ref() == Some(&want),
        format!(
            "request_upload asked for {} bytes with the file's SHA-256",
            expected.len()
        ),
        format!("request_upload asked for {got:?}, want {want}"),
    );
}

fn check_bucket(report: &mut Report, requests: &[Value], expected: &[u8]) -> Result<()> {
    let puts: Vec<_> = requests.iter().filter(|r| r["method"] == "PUT").collect();
    let [put] = puts[..] else {
        report.bad(format!("the bucket saw {} PUTs, want one", puts.len()));
        return Ok(());
    };
    let path = text(&put["url"]);
    report.check(
        path.starts_with("/bucket/"),
        format!("the bucket saw one PUT, to the slot's path: {path}"),
        format!("the PUT went to {path}"),
    );
    let got = decode(text(&put["bodyAsBase64"]))?;
    report.check(
        got == expected,
        format!("the bucket holds exactly the file, {} bytes", got.len()),
        format!(
            "the bucket holds {} bytes (SHA-256 {}), want {} bytes (SHA-256 {})",
            got.len(),
            sha256_hex(&got),
            expected.len(),
            sha256_hex(expected)
        ),
    );
    Ok(())
}

fn decode(base64: &str) -> Result<Vec<u8>> {
    let work = TempDir::new("base64")?;
    let file = work.path().join("body");
    std::fs::write(&file, base64)?;
    let out = std::process::Command::new("base64")
        .arg("-d")
        .arg(&file)
        .output()?;
    if !out.status.success() {
        bail!("the journal's body is not base64");
    }
    Ok(out.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_expected_report_is_over_the_cap() {
        assert_eq!(expected(false).len(), 3471);
        assert_eq!(expected(true).len(), 3472);
    }

    fn failed(check: impl FnOnce(&mut Report)) -> bool {
        let mut report = Report::default();
        check(&mut report);
        report.failed()
    }

    #[test]
    fn a_part_with_bytes_fails() {
        let part = |edit: fn(&mut Value)| {
            let mut part = json!({"filename": "report.md", "mediaType": "text/markdown", "data": {},
                "metadata": {uri::UPLOADS: {"uploadId": "up_e2e_0001"}}});
            edit(&mut part);
            let events = Events(vec![
                json!({"result": {"artifactUpdate": {"artifact": {"parts": [part]}}}}),
            ]);
            failed(|r| check_artifact(r, &events))
        };
        assert!(!part(|_| ()));
        assert!(part(|p| p["raw"] = json!("aGk=")));
        assert!(part(|p| p["data"] = json!({"a": 1})));
        assert!(part(|p| p["metadata"] = json!({})));
    }

    #[test]
    fn the_slot_and_the_bucket_need_the_very_bytes() {
        let ask = json!({"params": {"name": "request_upload", "arguments": {"size": 2, "sha256": sha256_hex(b"hi")}}});
        let requests = [
            json!({"method": "POST", "body": ask.to_string()}),
            json!({"method": "PUT", "url": "/bucket/1", "bodyAsBase64": "aGk="}),
        ];
        let checked = |want: &[u8]| {
            (
                failed(|r| check_slot(r, &requests, want)),
                failed(|r| check_bucket(r, &requests, want).unwrap()),
            )
        };
        assert_eq!(checked(b"hi"), (false, false));
        assert_eq!(checked(b"ho"), (true, true));
    }
}
