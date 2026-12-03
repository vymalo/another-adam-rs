//! Mixed batches (ADR 0098, slice D11): several runs' `Bulk` calls in one upload, bound to their runs by
//! a manifest the upload carries and by each run's own proof of its own line.
//!
//! **Off until [`ResponsesClient::with_mixed_batches`](crate::ResponsesClient::with_mixed_batches) is
//! called**, and only with batches on. This module holds the collector (calls of a short window become
//! one upload), the manifest and [`verify_upload`], the check a verifier in front of the model makes of an
//! upload. The wire contract is in the crate README, section *Mixed batches*.
//!
//! The rules of the upload, each enforced here before anything is sent, and by a verifier after:
//!
//! * a line whose body does not hash to its manifest entry refuses the **whole** upload;
//! * a run whose signer will not sign its own line is **not put in**: it takes the one-run path, which
//!   meets the same signer and fails with its refusal (never a silent drop);
//! * a run with no signer, or a call with no run, is not mixed either: an unsigned line cannot be bound;
//! * each run keeps its own job id, `batch:<id>#<its key>`.

use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use adam_cell::Cell;
use adam_model::{ErrorClass, JobId, ModelError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

use crate::background::Ctx;

/// The version of the manifest this crate writes and [`verify_upload`] reads.
pub const MANIFEST_VERSION: u64 = 1;

/// The name of the multipart part that carries the manifest in `POST /files`.
pub const MANIFEST_PART: &str = "adam_manifest";

/// The member of the batch's `metadata` that carries the SHA-256 (lowercase hex) of the manifest, so
/// `POST /batches` is bound, by its own signature, to the manifest uploaded with its input file.
pub const MANIFEST_METADATA: &str = "adam_manifest_sha256";

/// The separator of a mixed job id: `batch:<batch id>#<base64url of the job key>`.
pub(crate) const LINE_SEPARATOR: char = '#';

/// What a line says between its `url` and its body: the body starts right after the first one.
const BODY_MARK: &[u8] = b",\"body\":";

/// How many batches' lines the process remembers for the cancel rule.
const LEDGER_BATCHES: usize = 1024;

/// How calls of several runs are mixed ([`ResponsesClient::with_mixed_batches`](crate::ResponsesClient::with_mixed_batches)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixOptions {
    /// How long the first call of a batch waits for others before the upload is made. The calling
    /// run's submit waits this long at most.
    pub window: Duration,
    /// The most lines of one upload; the provider's cap is 50,000 and the file's is 200 MB, whichever
    /// comes first closes the batch at once.
    pub max_lines: usize,
}

impl Default for MixOptions {
    fn default() -> Self {
        Self {
            window: Duration::from_secs(10),
            max_lines: 1000,
        }
    }
}

impl MixOptions {
    /// A window and a line cap.
    #[must_use]
    pub const fn new(window: Duration, max_lines: usize) -> Self {
        Self { window, max_lines }
    }

    /// The options with the line cap held to what the provider takes (1 to 50,000).
    pub(crate) fn clamped(self) -> Self {
        Self {
            window: self.window,
            max_lines: self.max_lines.clamp(
                1,
                usize::try_from(crate::batch::MAX_REQUESTS).unwrap_or(usize::MAX),
            ),
        }
    }
}

/// The signature headers a run's credentials gave for its own line: what a verifier checks as it
/// checks the headers of a direct `POST` of that body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proof {
    /// `Turn-Signature`: a detached `COSE_Sign1` over the run, `POST`, the endpoint, the SHA-256 of the
    /// line's body and the prompt's nonce.
    pub turn_signature: String,
    /// `Prompt-Statement`, when the run has one.
    pub prompt_statement: Option<String>,
    /// `Prompt-User-Signature`, when the run has one.
    pub prompt_user_signature: Option<String>,
}

impl Proof {
    /// The proof in `headers` (the output of
    /// [`HttpEndpoint::signature_headers_at`](adam_model_http::HttpEndpoint::signature_headers_at)),
    /// or `None` when none is a `Turn-Signature`: a run with no signer.
    pub(crate) fn of(headers: &[(String, String)]) -> Option<Self> {
        let find = |name: &str| {
            headers
                .iter()
                .find(|(n, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, v)| v.clone())
        };
        Some(Self {
            turn_signature: find(adam_model::TURN_SIGNATURE_HEADER)?,
            prompt_statement: find(adam_model::PROMPT_STATEMENT_HEADER),
            prompt_user_signature: find(adam_model::PROMPT_USER_SIGNATURE_HEADER),
        })
    }

    fn to_json(&self) -> Value {
        let mut proof = json!({ "turn_signature": self.turn_signature });
        if let Some(statement) = &self.prompt_statement {
            proof["prompt_statement"] = json!(statement);
        }
        if let Some(user) = &self.prompt_user_signature {
            proof["prompt_user_signature"] = json!(user);
        }
        proof
    }
}

/// One line's entry of the manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestLine {
    /// The line's `custom_id`: the run's job key.
    pub custom_id: String,
    /// The run the line was made for (its `X-Run-Id`).
    pub run: String,
    /// SHA-256 of the line's body bytes, lowercase hex.
    pub body_sha256: String,
    /// The run's signature of its own line.
    pub proof: Proof,
}

/// The manifest of an upload, as [`verify_upload`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    /// The endpoint every line posts to (`/v1/responses`): the path the proofs are signed for.
    pub endpoint: String,
    /// Seconds since the epoch when the upload was assembled.
    pub created: u64,
    /// The window the collector waited, in seconds: the oldest proof is at most this much older than
    /// `created`, plus the time to sign it.
    pub window_secs: u64,
    /// SHA-256 of the whole JSONL file, lowercase hex.
    pub jsonl_sha256: String,
    /// One entry per line of the file, in file order.
    pub lines: Vec<ManifestLine>,
}

/// An upload a verifier accepts as far as the manifest goes: the manifest, and each line's body
/// bytes (borrowed from the file), ready for the signature checks that are the verifier's own.
#[derive(Debug)]
pub struct VerifiedUpload<'a> {
    /// The manifest, parsed.
    pub manifest: Manifest,
    /// `bodies[i]` is the exact body bytes of `manifest.lines[i]`.
    pub bodies: Vec<&'a [u8]>,
}

/// Why an upload is refused as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ManifestError {
    /// The manifest is not what [`MANIFEST_VERSION`] says (not JSON, a member missing, a wrong type).
    Malformed(String),
    /// The file's SHA-256 is not the manifest's.
    FileHash,
    /// The file has a different number of lines than the manifest has entries (or is empty, or does
    /// not end in a newline).
    Lines {
        /// Lines in the file.
        file: usize,
        /// Entries in the manifest.
        manifest: usize,
    },
    /// Line `index` is not `{"custom_id", "method": "POST", "url", "body"}` of the manifest's entry.
    Line {
        /// The line, from 0.
        index: usize,
        /// What is wrong.
        why: &'static str,
    },
    /// Line `index`'s body does not hash to its manifest entry: a line was changed after it was
    /// signed.
    BodyHash {
        /// The line, from 0.
        index: usize,
    },
    /// Two entries name one `custom_id`.
    Duplicate(String),
}

impl fmt::Display for ManifestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(why) => write!(f, "the manifest is malformed: {why}"),
            Self::FileHash => f.write_str("the file does not hash to the manifest's jsonl_sha256"),
            Self::Lines { file, manifest } => write!(
                f,
                "the file has {file} lines and the manifest {manifest} entries"
            ),
            Self::Line { index, why } => write!(f, "line {index}: {why}"),
            Self::BodyHash { index } => {
                write!(
                    f,
                    "line {index}: the body does not hash to its manifest entry"
                )
            }
            Self::Duplicate(id) => write!(f, "the custom_id `{id}` is in the manifest twice"),
        }
    }
}

impl std::error::Error for ManifestError {}

/// SHA-256 of `bytes`, lowercase hex.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The bytes of one JSONL line: `{"custom_id":C,"method":"POST","url":U,"body":B}` and `\n`, with `B`
/// exactly `body`. Built by hand so that the signed bytes are the sent bytes.
pub(crate) fn line_bytes(
    custom_id: &str,
    endpoint: &str,
    body: &[u8],
) -> Result<Vec<u8>, ModelError> {
    let string = |s: &str| {
        serde_json::to_vec(s)
            .map_err(|e| ModelError::invalid_request("a line is not serializable").with_source(e))
    };
    let mut line = Vec::with_capacity(body.len() + custom_id.len() + endpoint.len() + 64);
    line.extend_from_slice(b"{\"custom_id\":");
    line.extend(string(custom_id)?);
    line.extend_from_slice(b",\"method\":\"POST\",\"url\":");
    line.extend(string(endpoint)?);
    line.extend_from_slice(BODY_MARK);
    line.extend_from_slice(body);
    line.extend_from_slice(b"}\n");
    Ok(line)
}

/// The check a verifier makes of an upload before it looks at one signature: the file is the manifest's
/// (hash), has one line per entry in order, each line is the shape [`line_bytes`] writes for its entry
/// (a `custom_id` that is the entry's, `POST`, the manifest's endpoint, a body), and **each body hashes
/// to its entry**. One failure refuses the whole upload.
///
/// It checks no signature: the verifier then checks, for every line, `proof` against the run, `POST`,
/// the manifest's endpoint and the body in `bodies`, and the upload's own signature (README, *Mixed
/// batches*). `adam` calls it on the file it is about to send; a gateway calls it on the file it
/// received.
///
/// # Errors
///
/// [`ManifestError`], the first thing found wrong.
pub fn verify_upload<'a>(
    jsonl: &'a [u8],
    manifest: &[u8],
) -> Result<VerifiedUpload<'a>, ManifestError> {
    let manifest = parse_manifest(manifest)?;
    if sha256_hex(jsonl) != manifest.jsonl_sha256 {
        return Err(ManifestError::FileHash);
    }
    let lines: Vec<&[u8]> = jsonl
        .strip_suffix(b"\n")
        .map(|rest| rest.split(|b| *b == b'\n').collect())
        .unwrap_or_default();
    if lines.len() != manifest.lines.len() || lines.is_empty() {
        return Err(ManifestError::Lines {
            file: lines.len(),
            manifest: manifest.lines.len(),
        });
    }
    let mut seen = BTreeSet::new();
    let mut bodies = Vec::with_capacity(lines.len());
    for (index, (line, entry)) in lines.iter().zip(&manifest.lines).enumerate() {
        if !seen.insert(entry.custom_id.as_str()) {
            return Err(ManifestError::Duplicate(entry.custom_id.clone()));
        }
        let at = |why| ManifestError::Line { index, why };
        let mark = find(line, BODY_MARK).ok_or_else(|| at("no body"))?;
        let body = line[mark + BODY_MARK.len()..]
            .strip_suffix(b"}")
            .ok_or_else(|| at("does not end the object after the body"))?;
        let parsed: Value = serde_json::from_slice(line).map_err(|_| at("is not JSON"))?;
        let object = parsed.as_object().ok_or_else(|| at("is not an object"))?;
        if object.len() != 4
            || object.get("custom_id").and_then(Value::as_str) != Some(entry.custom_id.as_str())
            || object.get("method").and_then(Value::as_str) != Some("POST")
            || object.get("url").and_then(Value::as_str) != Some(manifest.endpoint.as_str())
        {
            return Err(at("is not the line of its manifest entry"));
        }
        let body_value: Value = serde_json::from_slice(body).map_err(|_| at("body is not JSON"))?;
        if object.get("body") != Some(&body_value) {
            return Err(at("body is not the line's body"));
        }
        if sha256_hex(body) != entry.body_sha256 {
            return Err(ManifestError::BodyHash { index });
        }
        bodies.push(body);
    }
    Ok(VerifiedUpload { manifest, bodies })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn parse_manifest(bytes: &[u8]) -> Result<Manifest, ManifestError> {
    let bad = |why: &str| ManifestError::Malformed(why.to_owned());
    let value: Value = serde_json::from_slice(bytes).map_err(|_| bad("not JSON"))?;
    if value.get("version").and_then(Value::as_u64) != Some(MANIFEST_VERSION) {
        return Err(bad("version"));
    }
    let text = |v: &Value, member: &str| {
        v.get(member)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| ManifestError::Malformed(format!("`{member}`")))
    };
    let number = |member: &str| {
        value
            .get(member)
            .and_then(Value::as_u64)
            .ok_or_else(|| ManifestError::Malformed(format!("`{member}`")))
    };
    let mut lines = Vec::new();
    for entry in value
        .get("lines")
        .and_then(Value::as_array)
        .ok_or_else(|| bad("`lines`"))?
    {
        let proof = entry.get("proof").ok_or_else(|| bad("`proof`"))?;
        let optional = |member: &str| proof.get(member).and_then(Value::as_str).map(str::to_owned);
        lines.push(ManifestLine {
            custom_id: text(entry, "custom_id")?,
            run: text(entry, "run")?,
            body_sha256: text(entry, "body_sha256")?,
            proof: Proof {
                turn_signature: text(proof, "turn_signature")?,
                prompt_statement: optional("prompt_statement"),
                prompt_user_signature: optional("prompt_user_signature"),
            },
        });
    }
    Ok(Manifest {
        endpoint: text(&value, "endpoint")?,
        created: number("created")?,
        window_secs: number("window_secs")?,
        jsonl_sha256: text(&value, "jsonl_sha256")?,
        lines,
    })
}

/// The mixing a client was given: its options and the collector its clones share.
#[derive(Clone)]
pub(crate) struct Mixing {
    pub(crate) options: MixOptions,
    pub(crate) collector: Arc<Collector>,
}

/// A call waiting in the collector.
pub(crate) struct Entry {
    pub(crate) custom_id: String,
    pub(crate) run: String,
    pub(crate) body: Vec<u8>,
    pub(crate) body_sha256: String,
    pub(crate) proof: Proof,
    pub(crate) ctx: Ctx,
    pub(crate) waiters: Vec<oneshot::Sender<Result<JobId, ModelError>>>,
}

impl Entry {
    fn line_len(&self, endpoint: &str) -> u64 {
        (self.body.len() + self.custom_id.len() + endpoint.len() + 64) as u64
    }
}

/// An upload ready to send: the file, the manifest and the manifest's hash.
pub(crate) struct Upload {
    pub(crate) jsonl: Vec<u8>,
    pub(crate) manifest: Vec<u8>,
    pub(crate) manifest_sha256: String,
}

/// The file and the manifest of `entries`, **checked with [`verify_upload`] before they are returned**:
/// an entry whose body no longer hashes to its entry refuses the whole upload.
pub(crate) fn assemble(
    entries: &[Entry],
    endpoint: &str,
    window: Duration,
) -> Result<Upload, ModelError> {
    let mut jsonl = Vec::new();
    for entry in entries {
        jsonl.extend(line_bytes(&entry.custom_id, endpoint, &entry.body)?);
    }
    let lines: Vec<Value> = entries
        .iter()
        .map(|e| {
            json!({
                "custom_id": e.custom_id,
                "run": e.run,
                "body_sha256": e.body_sha256,
                "proof": e.proof.to_json(),
            })
        })
        .collect();
    let created = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let manifest = serde_json::to_vec(&json!({
        "version": MANIFEST_VERSION,
        "endpoint": endpoint,
        "created": created,
        "window_secs": window.as_secs().max(1),
        "jsonl_sha256": sha256_hex(&jsonl),
        "lines": lines,
    }))
    .map_err(|e| ModelError::invalid_request("the manifest is not serializable").with_source(e))?;
    verify_upload(&jsonl, &manifest).map_err(|e| {
        ModelError::invalid_request(format!("the mixed batch upload is refused: {e}"))
    })?;
    Ok(Upload {
        jsonl,
        manifest_sha256: sha256_hex(&manifest),
        manifest,
    })
}

/// A failure of the shared upload as each waiting run gets it. A [`ModelError`] is not `Clone`, so
/// each run gets one of its class (and the message); a refusal that parks the run is not kept.
pub(crate) fn replicate(error: &ModelError) -> ModelError {
    use adam_model::Classify as _;
    let message = format!("the mixed batch could not be created: {error}");
    match error.class() {
        ErrorClass::RateLimited => ModelError::RateLimited {
            retry_after: error.retry_after(),
        },
        ErrorClass::Transient => ModelError::transient(message),
        ErrorClass::Unauthenticated => ModelError::Auth(message),
        ErrorClass::NotFound => ModelError::not_found(message),
        ErrorClass::Unsupported => ModelError::unsupported(message),
        _ => ModelError::invalid_request(message),
    }
}

/// The calls of the window that is open, and the lines of the batches this process made.
#[derive(Default)]
pub(crate) struct Collector {
    pending: Cell<Pending>,
    ledger: Cell<Ledger>,
}

#[derive(Default)]
struct Pending {
    entries: Vec<Entry>,
    bytes: u64,
    generation: u64,
}

impl Pending {
    fn take(&mut self) -> Vec<Entry> {
        self.generation += 1;
        self.bytes = 0;
        std::mem::take(&mut self.entries)
    }
}

#[derive(Default)]
struct Ledger {
    batches: VecDeque<(String, BatchLines)>,
}

struct BatchLines {
    lines: BTreeSet<String>,
    cancelled: BTreeSet<String>,
}

/// What [`Collector::add`] asks of the caller.
#[derive(Default)]
pub(crate) struct Added {
    /// Batches to upload now.
    pub(crate) flush: Vec<Vec<Entry>>,
    /// The window of this generation opened: upload what is pending when it ends.
    pub(crate) timer: Option<u64>,
}

/// What a cancel of one run's line means for its batch.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CancelRule {
    /// Every line of the batch is cancelled: cancel the batch at the provider.
    Batch,
    /// Another run still waits on the batch, or this process does not know the batch's lines: the run
    /// abandons its line and the batch goes on.
    Abandon,
}

impl Collector {
    pub(crate) fn add(&self, entry: Entry, endpoint: &str, options: MixOptions) -> Added {
        self.pending.with(|p| {
            let mut added = Added::default();
            if let Some(same) = p
                .entries
                .iter_mut()
                .find(|e| e.custom_id == entry.custom_id)
            {
                // The same call again (a resubmit within the window): one line, every waiter.
                same.waiters.extend(entry.waiters);
                return added;
            }
            let size = entry.line_len(endpoint);
            if !p.entries.is_empty() && p.bytes + size > crate::batch::MAX_BYTES {
                added.flush.push(p.take());
            }
            let first = p.entries.is_empty();
            p.bytes += size;
            p.entries.push(entry);
            if first {
                added.timer = Some(p.generation);
            }
            if p.entries.len() >= options.max_lines {
                added.flush.push(p.take());
                added.timer = None;
            }
            added
        })
    }

    /// The calls of the window of `generation`, if it is still the open one.
    pub(crate) fn take_window(&self, generation: u64) -> Vec<Entry> {
        self.pending.with(|p| {
            if p.generation == generation {
                p.take()
            } else {
                Vec::new()
            }
        })
    }

    /// Remember the lines of a batch this process made.
    pub(crate) fn record(&self, batch: &str, lines: impl IntoIterator<Item = String>) {
        self.ledger.with(|l| {
            if l.batches.len() >= LEDGER_BATCHES {
                l.batches.pop_front();
            }
            l.batches.push_back((
                batch.to_owned(),
                BatchLines {
                    lines: lines.into_iter().collect(),
                    cancelled: BTreeSet::new(),
                },
            ));
        });
    }

    /// Note that the run of `line` cancelled, and say whether the provider's batch is cancelled too:
    /// only when every line of it is.
    pub(crate) fn cancel_line(&self, batch: &str, line: &str) -> CancelRule {
        self.ledger.with(|l| {
            let Some((_, lines)) = l.batches.iter_mut().find(|(id, _)| id == batch) else {
                return CancelRule::Abandon;
            };
            if !lines.lines.contains(line) {
                return CancelRule::Abandon;
            }
            lines.cancelled.insert(line.to_owned());
            if lines.cancelled.len() == lines.lines.len() {
                CancelRule::Batch
            } else {
                CancelRule::Abandon
            }
        })
    }
}

/// The job id of a run's line in the batch `batch`.
pub(crate) fn job_id(batch: &str, custom_id: &str) -> JobId {
    use base64::Engine as _;
    JobId::new(format!(
        "batch:{batch}{LINE_SEPARATOR}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(custom_id)
    ))
}

/// The key of the line a mixed job id names; `None` for a one-run batch's id (and for a suffix that
/// is not base64url of UTF-8).
pub(crate) fn line_of(id: &JobId) -> Option<String> {
    use base64::Engine as _;
    let (_, line) = id.as_str().split_once(LINE_SEPARATOR)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(line)
        .ok()?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use adam_model::{Classify, ModelRequest};
    use secrecy::SecretString;
    use wiremock::MockServer;

    use super::*;
    use crate::{BatchOptions, ResponsesClient, ResponsesConfig};

    fn entry(custom: &str, run: &str, body: &str) -> Entry {
        Entry {
            custom_id: custom.to_owned(),
            run: run.to_owned(),
            body: body.as_bytes().to_vec(),
            body_sha256: sha256_hex(body.as_bytes()),
            proof: Proof {
                turn_signature: format!("sig-{run}"),
                prompt_statement: None,
                prompt_user_signature: None,
            },
            ctx: Ctx::of(&ModelRequest::new("m")),
            waiters: Vec::new(),
        }
    }

    fn two() -> Vec<Entry> {
        vec![
            entry("run-a/model:1", "run-a", r#"{"input":"a\nb","model":"m"}"#),
            entry("run-b/model:2", "run-b", r#"{"input":"b","model":"m"}"#),
        ]
    }

    #[test]
    fn an_upload_of_two_runs_verifies_and_gives_each_body_back() {
        let upload = assemble(&two(), "/v1/responses", Duration::from_secs(5)).unwrap();
        let verified = verify_upload(&upload.jsonl, &upload.manifest).unwrap();
        assert_eq!(verified.manifest.lines.len(), 2);
        assert_eq!(verified.manifest.lines[1].run, "run-b");
        assert_eq!(verified.bodies[0], br#"{"input":"a\nb","model":"m"}"#);
        assert_eq!(upload.manifest_sha256, sha256_hex(&upload.manifest));
    }

    #[test]
    fn a_changed_line_refuses_the_whole_upload() {
        let upload = assemble(&two(), "/v1/responses", Duration::from_secs(5)).unwrap();
        // The file changed: it is not the manifest's file.
        let mut changed = upload.jsonl.clone();
        let at = find(&changed, b"\"input\":\"b\"").unwrap() + 9;
        changed[at] = b'X';
        assert_eq!(
            verify_upload(&changed, &upload.manifest).unwrap_err(),
            ManifestError::FileHash
        );
        // The file changed and the manifest's file hash was made to follow: the body hash catches it.
        let mut manifest: Value = serde_json::from_slice(&upload.manifest).unwrap();
        manifest["jsonl_sha256"] = json!(sha256_hex(&changed));
        let manifest = serde_json::to_vec(&manifest).unwrap();
        assert_eq!(
            verify_upload(&changed, &manifest).unwrap_err(),
            ManifestError::BodyHash { index: 1 }
        );
    }

    #[test]
    fn a_line_that_is_not_its_entrys_is_refused() {
        let upload = assemble(&two(), "/v1/responses", Duration::from_secs(5)).unwrap();
        let mut manifest: Value = serde_json::from_slice(&upload.manifest).unwrap();
        // Entries swapped: line 0 is not the line of the entry that names run-b's key.
        manifest["lines"].as_array_mut().unwrap().reverse();
        let manifest = serde_json::to_vec(&manifest).unwrap();
        assert!(matches!(
            verify_upload(&upload.jsonl, &manifest),
            Err(ManifestError::Line { index: 0, .. })
        ));
        // A line more than the manifest has.
        let mut longer = upload.jsonl.clone();
        longer.extend(&upload.jsonl[..upload.jsonl.iter().position(|b| *b == b'\n').unwrap() + 1]);
        let mut manifest: Value = serde_json::from_slice(&upload.manifest).unwrap();
        manifest["jsonl_sha256"] = json!(sha256_hex(&longer));
        let manifest = serde_json::to_vec(&manifest).unwrap();
        assert!(matches!(
            verify_upload(&longer, &manifest),
            Err(ManifestError::Lines {
                file: 3,
                manifest: 2
            })
        ));
        // A manifest of another version, and one that is not JSON.
        assert!(matches!(
            verify_upload(&upload.jsonl, b"nope"),
            Err(ManifestError::Malformed(_))
        ));
    }

    #[test]
    fn two_entries_of_one_key_are_refused() {
        let same = vec![
            entry("k", "run-a", r#"{"a":1}"#),
            entry("k", "run-b", r#"{"a":2}"#),
        ];
        let error = assemble(&same, "/v1/responses", Duration::from_secs(5))
            .err()
            .unwrap();
        assert_eq!(error.class(), adam_model::ErrorClass::Invalid);
    }

    #[test]
    fn a_body_that_no_longer_hashes_refuses_assembly() {
        let mut entries = two();
        entries[0].body[3] = b'Z';
        let error = assemble(&entries, "/v1/responses", Duration::from_secs(5))
            .err()
            .unwrap();
        assert_eq!(error.class(), adam_model::ErrorClass::Invalid, "{error}");
    }

    /// The flush of an upload with a changed line sends nothing, and tells every run why.
    #[tokio::test]
    async fn a_refused_upload_sends_nothing_and_tells_every_run() {
        let server = MockServer::start().await;
        let client = ResponsesClient::new(ResponsesConfig::new(
            format!("{}/v1", server.uri()),
            SecretString::from("k"),
        ))
        .unwrap()
        .with_batch(BatchOptions::default())
        .with_mixed_batches(MixOptions::default());
        let mut entries = two();
        let mut waiting = Vec::new();
        for e in &mut entries {
            let (tx, rx) = oneshot::channel();
            e.waiters.push(tx);
            waiting.push(rx);
        }
        entries[1].body[3] = b'Z';
        client.flush_mixed(entries).await;
        for rx in waiting {
            let error = rx.await.unwrap().expect_err("the upload is refused");
            assert_eq!(error.class(), adam_model::ErrorClass::Invalid, "{error}");
        }
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[test]
    fn a_job_id_names_its_line_and_a_batch_cancels_only_when_every_line_did() {
        let id = job_id("batch_1", "run-a/model:1");
        assert_eq!(line_of(&id).as_deref(), Some("run-a/model:1"));
        assert_eq!(line_of(&JobId::new("batch:batch_1")), None);
        let collector = Collector::default();
        collector.record("batch_1", ["a".to_owned(), "b".to_owned()]);
        assert_eq!(collector.cancel_line("batch_1", "a"), CancelRule::Abandon);
        assert_eq!(
            collector.cancel_line("batch_1", "a"),
            CancelRule::Abandon,
            "twice is the same"
        );
        assert_eq!(collector.cancel_line("batch_1", "b"), CancelRule::Batch);
        assert_eq!(
            collector.cancel_line("batch_2", "b"),
            CancelRule::Abandon,
            "unknown batch"
        );
    }

    #[test]
    fn the_window_of_a_generation_is_taken_once_and_a_cap_closes_it() {
        let collector = Collector::default();
        let options = MixOptions::new(Duration::from_secs(1), 2);
        let first = collector.add(entry("a", "run-a", "{}"), "/v1/responses", options);
        let generation = first.timer.expect("the first call opens the window");
        assert!(first.flush.is_empty());
        // The same call again joins its line.
        let again = collector.add(entry("a", "run-a", "{}"), "/v1/responses", options);
        assert!(again.timer.is_none() && again.flush.is_empty());
        // The second line reaches the cap: uploaded now, and the old timer finds nothing.
        let second = collector.add(entry("b", "run-b", "{}"), "/v1/responses", options);
        assert_eq!(second.flush.len(), 1);
        assert_eq!(second.flush[0].len(), 2);
        assert!(collector.take_window(generation).is_empty());
    }
}
