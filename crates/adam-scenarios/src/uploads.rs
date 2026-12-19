//! The `uploads/v1` scenarios: a file over the inline limit goes to a presigned slot.
//!
//! The steps run the agent's real client: `ShareText` (the tool that decides inline or by
//! reference), `send_by_reference`, `UiUploads`, the thread-tools client and the `PUT` of
//! `Uploader`. Two fakes stand where the orchestrator and the bucket stand: the thread-tools
//! endpoint of `adam-mcp-testkit`, which answers `request_upload`, and a `wiremock` server that
//! takes the `PUT`. Both listen on an ephemeral port of this scenario alone.

use std::sync::Arc;

use adam_a2a_runtime::{CONTEXT_THREAD_TOOLS, CONTEXT_UPLOADS, artifact_of};
use adam_llm_agent::{Tool, ToolCtx, ToolOutput};
use adam_mcp::{McpPolicy, REQUEST_UPLOAD, UploadError, UploadRequest, Uploaded};
use adam_mcp_testkit::{LogCapture, ThreadToolsServer};
use adam_runtime::{Artifact, ArtifactRef, CollectingSink};
use cucumber::step::{Collection, Context};
use futures::future::LocalBoxFuture;
use regex::Regex;
use serde_json::{Map, Value, json};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::world::ScenarioWorld;

const TOKEN: &str = "thread-token-9f3a";
const SIGNATURE: &str = "X-Amz-Signature=sigsecret77";
const UPLOAD_ID: &str = "k1.cGF5bG9hZA.mac";
const FILENAME: &str = "report.txt";
const MEDIA_TYPE: &str = "text/plain";
const MARKER: &str = "UPLOADED-BYTES-MARKER";

/// What the thread tools signed for the file: the slot the agent was given.
#[derive(Debug, Clone)]
struct Signed {
    /// The path and query of the signed URL.
    path_and_query: String,
    /// The headers the `PUT` must carry.
    headers: Vec<(String, String)>,
    /// The URL as a whole, which no output may hold.
    url: String,
}

/// How the thread tools answer `request_upload`.
#[derive(Debug, Clone, Default)]
enum Answer {
    /// A slot signed for the file asked about.
    #[default]
    Slot,
    /// A tool error whose text starts with this contract code.
    Refuse(String),
}

/// The state of one `uploads/v1` scenario.
#[derive(Default)]
pub struct Rig {
    thread: Option<ThreadToolsServer>,
    bucket: Option<MockServer>,
    logs: Option<LogCapture>,
    sink: CollectingSink,
    threshold: u64,
    uploads_offered: bool,
    grant: bool,
    answer: Answer,
    put_status: Option<u16>,
    bytes: Vec<u8>,
    signed: Option<Signed>,
    output: Option<ToolOutput>,
    client: Option<Result<Uploaded, UploadError>>,
}

impl std::fmt::Debug for Rig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rig").finish_non_exhaustive()
    }
}

impl Rig {
    fn thread(&self) -> &ThreadToolsServer {
        self.thread
            .as_ref()
            .unwrap_or_else(|| panic!("a Given step starts the thread tools first"))
    }

    fn bucket(&self) -> &MockServer {
        self.bucket
            .as_ref()
            .unwrap_or_else(|| panic!("a Given step starts the store first"))
    }

    fn output(&self) -> &ToolOutput {
        self.output
            .as_ref()
            .unwrap_or_else(|| panic!("a When step shares the file first"))
    }

    fn artifact(&self) -> &Artifact {
        self.output()
            .artifacts
            .first()
            .unwrap_or_else(|| panic!("the tool shared no artifact"))
    }

    /// The context a message gives the run: what it activated and the grant it carried.
    fn context(&self) -> Map<String, Value> {
        let mut context = Map::new();
        if self.grant {
            context.insert(
                CONTEXT_THREAD_TOOLS.to_owned(),
                json!({"url": self.thread().url("t1"), "token": TOKEN,
                       "expiresAt": "2099-01-01T00:00:00Z"}),
            );
        }
        if self.uploads_offered {
            context.insert(
                CONTEXT_UPLOADS.to_owned(),
                json!({"maxBytes": 1_073_741_824u64, "ttlSecs": 300}),
            );
        }
        context
    }

    /// Make the file and tell the thread tools how to answer for it.
    fn prepare(&mut self, len: usize) -> UploadRequest {
        let mut text = format!("{MARKER} ").into_bytes();
        while text.len() < len {
            text.extend_from_slice(b"lorem ipsum dolor sit amet ");
        }
        text.truncate(len);
        self.bytes = text;
        let request = UploadRequest::for_bytes(FILENAME, MEDIA_TYPE, &self.bytes);
        match self.answer.clone() {
            Answer::Slot => {
                let path_and_query = format!(
                    "/artifacts/threads/t1/{}?X-Amz-Expires=300&{SIGNATURE}",
                    request.sha256()
                );
                let signed = Signed {
                    url: format!("{}{path_and_query}", self.bucket().uri()),
                    path_and_query,
                    headers: vec![
                        ("content-type".to_owned(), MEDIA_TYPE.to_owned()),
                        (
                            "x-amz-checksum-sha256".to_owned(),
                            "Y2hlY2tzdW0=".to_owned(),
                        ),
                        ("x-amz-meta-sha256".to_owned(), request.sha256().to_owned()),
                    ],
                };
                let headers: Map<String, Value> = signed
                    .headers
                    .iter()
                    .map(|(n, v)| (n.clone(), Value::String(v.clone())))
                    .collect();
                self.thread().set_structured_answer(
                    REQUEST_UPLOAD,
                    json!({"uploadId": UPLOAD_ID, "url": signed.url, "method": "PUT",
                           "headers": headers, "expiresAt": "2099-01-01T00:00:00Z"}),
                    false,
                );
                self.signed = Some(signed);
            }
            Answer::Refuse(code) => self.thread().set_structured_answer(
                REQUEST_UPLOAD,
                json!(format!("{code}: the slot was refused")),
                true,
            ),
        }
        request
    }

    /// The log lines of the agent's side: the ones adam's own crates and `reqwest` (the `PUT`)
    /// wrote. The capture is of the whole process, which holds the fake orchestrator too, and
    /// `rmcp` prints every message it sends or receives at `TRACE`, the slot included. That text
    /// is a library's own trace of the wire, not what adam logs, so it is left out.
    fn agent_log(&self) -> String {
        let log = self.logs.as_ref().map(LogCapture::text).unwrap_or_default();
        assert!(
            log.contains("StreamableHttpClientWorker"),
            "the capture saw nothing of the run: {log}"
        );
        log.lines()
            .filter(|line| line.contains("adam_") || line.contains("reqwest"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Every text the model or the person is shown: the tool's words, its artifact in the form the
    /// journal keeps, the events of the run and what was logged. The artifact's own `uploadId` is
    /// the one place the id may be, so it is left out of this list.
    fn shown(&self) -> Vec<(&'static str, String)> {
        let output = self.output();
        let mut shown = vec![("the tool result", output.content.clone())];
        for artifact in &output.artifacts {
            shown.push((
                "the journal's artifact",
                serde_json::to_string(&ArtifactRef::from(artifact)).unwrap_or_default(),
            ));
        }
        shown.push(("the run's events", format!("{:?}", self.sink.events())));
        shown.push(("the log", self.agent_log()));
        shown
    }
}

macro_rules! step {
    ($name:ident, |$w:ident, $c:ident| $body:block) => {
        fn $name<'a>($w: &'a mut ScenarioWorld, $c: Context) -> LocalBoxFuture<'a, ()> {
            Box::pin(async move $body)
        }
    };
}

fn capture<'a>(ctx: &'a Context, name: &str) -> &'a str {
    ctx.matches
        .iter()
        .find(|(n, _)| n.as_deref() == Some(name))
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("the step has no capture named {name:?}"))
}

fn number(ctx: &Context, name: &str) -> u64 {
    capture(ctx, name)
        .parse()
        .unwrap_or_else(|e| panic!("{name} is not a number: {e}"))
}

step!(a_store_and_thread_tools, |w, _c| {
    let bucket = MockServer::start().await;
    w.uploads.bucket = Some(bucket);
    w.uploads.thread = Some(ThreadToolsServer::start(&[TOKEN]).await);
    w.uploads.logs = Some(LogCapture::start());
    w.uploads.put_status = Some(200);
});

step!(inline_limit, |w, c| {
    w.uploads.threshold = number(&c, "n");
});

step!(message_with_grant, |w, _c| {
    w.uploads.uploads_offered = true;
    w.uploads.grant = true;
});

step!(message_without_grant, |w, _c| {
    w.uploads.uploads_offered = true;
    w.uploads.grant = false;
});

step!(message_not_activated, |w, _c| {
    w.uploads.uploads_offered = false;
    w.uploads.grant = true;
});

step!(thread_tools_refuse, |w, c| {
    w.uploads.answer = Answer::Refuse(capture(&c, "code").to_owned());
});

step!(store_refuses, |w, c| {
    w.uploads.put_status = Some(
        number(&c, "status")
            .try_into()
            .unwrap_or_else(|_| panic!("not an HTTP status")),
    );
});

/// Starts the store's answer to the `PUT`, then runs `share`.
async fn mount_store(w: &ScenarioWorld) {
    let status = w.uploads.put_status.unwrap_or(200);
    Mock::given(method("PUT"))
        .respond_with(ResponseTemplate::new(status))
        .mount(w.uploads.bucket())
        .await;
}

step!(agent_shares, |w, c| {
    let request = w.uploads.prepare(number(&c, "n") as usize);
    mount_store(w).await;
    let ui = adam_ui::Ui::new(McpPolicy::default());
    let share = ui.share_text(ui.uploads(w.uploads.threshold));
    let ctx = ToolCtx::detached("share_text", "call-1", Arc::new(w.uploads.sink.clone()))
        .with_context(w.uploads.context());
    let content = String::from_utf8(w.uploads.bytes.clone())
        .unwrap_or_else(|e| panic!("the file is text: {e}"));
    // The size the tool measures is the file's own: the scrub removes nothing from it.
    assert_eq!(content.len(), request.size() as usize);
    let output = share
        .call(&ctx, json!({"name": FILENAME, "content": content}))
        .await
        .unwrap_or_else(|e| panic!("the tool failed instead of answering: {e}"));
    w.uploads.output = Some(output);
});

step!(client_sends, |w, c| {
    let request = w.uploads.prepare(number(&c, "n") as usize);
    mount_store(w).await;
    let ui = adam_ui::Ui::new(McpPolicy::default());
    let access = ui
        .upload_access(&w.uploads.context())
        .unwrap_or_else(|e| panic!("the run can upload: {e}"));
    let bytes = w.uploads.bytes.clone();
    w.uploads.client = Some(ui.upload(&access, &request, bytes).await);
});

async fn puts(w: &ScenarioWorld) -> Vec<wiremock::Request> {
    w.uploads
        .bucket()
        .received_requests()
        .await
        .unwrap_or_default()
        .into_iter()
        .filter(|r| r.method.as_str() == "PUT")
        .collect()
}

step!(one_slot_asked, |w, _c| {
    let request = UploadRequest::for_bytes(FILENAME, MEDIA_TYPE, &w.uploads.bytes);
    let calls = w.uploads.thread().calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, REQUEST_UPLOAD);
    assert_eq!(
        calls[0].1,
        json!({"filename": FILENAME, "mediaType": MEDIA_TYPE,
               "size": request.size(), "sha256": request.sha256()})
    );
});

step!(no_slot_asked, |w, _c| {
    assert_eq!(w.uploads.thread().calls(), vec![]);
});

step!(one_put_with_bytes, |w, _c| {
    let puts = puts(w).await;
    assert_eq!(puts.len(), 1, "{} PUT(s)", puts.len());
    assert_eq!(puts[0].body, w.uploads.bytes);
});

step!(no_put, |w, _c| {
    assert_eq!(puts(w).await.len(), 0);
});

step!(put_went_to_signed_path, |w, _c| {
    let signed = w.uploads.signed.clone().unwrap_or_else(|| panic!("signed"));
    let puts = puts(w).await;
    let url = &puts.first().unwrap_or_else(|| panic!("no PUT")).url;
    let got = format!("{}?{}", url.path(), url.query().unwrap_or_default());
    assert_eq!(got, signed.path_and_query);
});

step!(put_carried_signed_headers, |w, _c| {
    let signed = w.uploads.signed.clone().unwrap_or_else(|| panic!("signed"));
    let puts = puts(w).await;
    let put = puts.first().unwrap_or_else(|| panic!("no PUT"));
    for (name, value) in &signed.headers {
        let got = put
            .headers
            .get(name.as_str())
            .unwrap_or_else(|| panic!("the PUT has no {name} header"));
        assert_eq!(got.to_str().ok(), Some(value.as_str()), "{name}");
    }
});

step!(put_carried_no_credential, |w, _c| {
    let puts = puts(w).await;
    let put = puts.first().unwrap_or_else(|| panic!("no PUT"));
    assert!(put.headers.get("authorization").is_none());
    let all = format!("{:?}", put.headers);
    assert!(!all.contains(TOKEN), "{all}");
});

step!(artifact_names_upload, |w, _c| {
    let out = w.uploads.output();
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(out.artifacts.len(), 1);
    let artifact = w.uploads.artifact();
    assert!(artifact.file.is_none(), "the artifact holds bytes");
    assert_eq!(
        artifact.data,
        json!({"filename": FILENAME, "mediaType": MEDIA_TYPE, "uploadId": UPLOAD_ID})
    );
    // As the orchestrator receives it: one part, the id in the extension's metadata, no raw bytes.
    let served =
        artifact_of(&ArtifactRef::from(artifact), None).unwrap_or_else(|| panic!("served"));
    let wire = serde_json::to_string(&served).unwrap_or_default();
    assert!(wire.contains(UPLOAD_ID), "{wire}");
    assert!(!wire.contains("\"raw\""), "{wire}");
    assert!(!wire.contains(MARKER), "{wire}");
});

step!(artifact_inline, |w, c| {
    let out = w.uploads.output();
    assert!(!out.is_error, "{}", out.content);
    let file = w
        .uploads
        .artifact()
        .file
        .as_ref()
        .unwrap_or_else(|| panic!("no raw file"));
    assert_eq!(file.bytes.len() as u64, number(&c, "n"));
});

step!(tool_error_names_code, |w, c| {
    let out = w.uploads.output();
    assert!(out.is_error, "{}", out.content);
    let code = capture(&c, "code");
    assert!(
        out.content.contains(&format!("({code})")),
        "{}",
        out.content
    );
    assert!(out.content.contains("not shared"), "{}", out.content);
});

step!(tool_error_names_status, |w, c| {
    let out = w.uploads.output();
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains(capture(&c, "status")),
        "{}",
        out.content
    );
    assert!(out.content.contains("not shared"), "{}", out.content);
});

step!(tool_error_says_unavailable, |w, _c| {
    let out = w.uploads.output();
    assert!(out.is_error, "{}", out.content);
    assert!(
        out.content.contains("too large to share inline"),
        "{}",
        out.content
    );
    assert!(
        out.content.contains("uploads are not available"),
        "{}",
        out.content
    );
});

step!(nothing_shared, |w, _c| {
    assert!(w.uploads.output().artifacts.is_empty());
});

step!(no_secret_shown, |w, _c| {
    let signed = w.uploads.signed.clone();
    for (what, text) in w.uploads.shown() {
        for secret in [SIGNATURE, "X-Amz", &w.uploads.bucket().uri()] {
            assert!(!text.contains(secret), "{what} holds {secret}: {text}");
        }
        if let Some(signed) = &signed {
            assert!(!text.contains(&signed.url), "{what} holds the URL");
        }
        assert!(!text.contains(MARKER), "{what} holds the file's bytes");
    }
});

step!(no_upload_id_in_words, |w, _c| {
    let out = w.uploads.output();
    assert!(!out.content.contains(UPLOAD_ID), "{}", out.content);
    for (what, text) in [
        ("the run's events", format!("{:?}", w.uploads.sink.events())),
        ("the log", w.uploads.agent_log()),
    ] {
        assert!(!text.contains(UPLOAD_ID), "{what}: {text}");
    }
});

step!(client_ok, |w, _c| {
    let done = w
        .uploads
        .client
        .clone()
        .unwrap_or_else(|| panic!("no upload"));
    assert_eq!(done.map(|u| u.upload_id), Ok(UPLOAD_ID.to_owned()));
});

step!(client_refused_with_code, |w, c| {
    match w.uploads.client.clone() {
        Some(Err(UploadError::Refused { code, .. })) => assert_eq!(code, capture(&c, "code")),
        other => panic!("expected a refusal, got {other:?}"),
    }
});

step!(client_put_rejected, |w, c| {
    match w.uploads.client.clone() {
        Some(Err(UploadError::PutRejected(status))) => {
            assert_eq!(u64::from(status), number(&c, "status"));
        }
        other => panic!("expected the store's refusal, got {other:?}"),
    }
});

step!(client_error_shows_no_secret, |w, _c| {
    let Some(Err(error)) = w.uploads.client.clone() else {
        panic!("the upload did not fail");
    };
    let text = format!("{error} {error:?}");
    for secret in [SIGNATURE, "X-Amz", &w.uploads.bucket().uri(), TOKEN] {
        assert!(!text.contains(secret), "{text}");
    }
});

/// The steps of the `uploads` area.
pub fn register(collection: Collection<ScenarioWorld>) -> Collection<ScenarioWorld> {
    let re = |pattern: &str| {
        Regex::new(pattern).unwrap_or_else(|e| panic!("bad step pattern {pattern}: {e}"))
    };
    collection
        .given(
            None,
            re(r"^a presigning store and thread tools that sign upload slots$"),
            a_store_and_thread_tools,
        )
        .given(None, re(r"^the inline limit is (?<n>\d+) bytes$"), inline_limit)
        .given(
            None,
            re(r"^a message that activated uploads and carries the thread-tools grant$"),
            message_with_grant,
        )
        .given(
            None,
            re(r"^a message that activated uploads and carries no thread-tools grant$"),
            message_without_grant,
        )
        .given(
            None,
            re(r"^a message that did not activate uploads and carries the thread-tools grant$"),
            message_not_activated,
        )
        .given(
            None,
            re(r#"^the thread tools refuse the slot with "(?<code>[a-z_]+)"$"#),
            thread_tools_refuse,
        )
        .given(
            None,
            re(r"^the store answers the PUT with status (?<status>\d+)$"),
            store_refuses,
        )
        .when(
            None,
            re(r"^the agent shares a text file of (?<n>\d+) bytes$"),
            agent_shares,
        )
        .when(
            None,
            re(r"^the upload client sends a text file of (?<n>\d+) bytes$"),
            client_sends,
        )
        .then(
            None,
            re(r"^the thread tools were asked for one slot, with the file's name, size and SHA-256$"),
            one_slot_asked,
        )
        .then(None, re(r"^the thread tools were asked for no slot$"), no_slot_asked)
        .then(
            None,
            re(r"^the store received exactly one PUT with the file's bytes$"),
            one_put_with_bytes,
        )
        .then(None, re(r"^the store received no PUT$"), no_put)
        .then(
            None,
            re(r"^the PUT went to the signed path and query$"),
            put_went_to_signed_path,
        )
        .then(
            None,
            re(r"^the PUT carried every signed header with its signed value$"),
            put_carried_signed_headers,
        )
        .then(
            None,
            re(r"^the PUT carried no thread-tools credential$"),
            put_carried_no_credential,
        )
        .then(
            None,
            re(r"^the artifact names the upload id and holds no bytes$"),
            artifact_names_upload,
        )
        .then(
            None,
            re(r"^the artifact is the raw file of (?<n>\d+) bytes$"),
            artifact_inline,
        )
        .then(
            None,
            re(r#"^the tool result is an error naming "(?<code>[a-z_]+)"$"#),
            tool_error_names_code,
        )
        .then(
            None,
            re(r"^the tool result is an error naming status (?<status>\d+)$"),
            tool_error_names_status,
        )
        .then(
            None,
            re(r"^the tool result says the file is too large to share inline and uploads are not available$"),
            tool_error_says_unavailable,
        )
        .then(None, re(r"^no artifact is shared$"), nothing_shared)
        .then(
            None,
            re(r"^neither the model's text, the journal, the events nor the log hold the URL, the signature or the file's bytes$"),
            no_secret_shown,
        )
        .then(
            None,
            re(r"^neither the model's text, the events nor the log hold the upload id$"),
            no_upload_id_in_words,
        )
        .then(None, re(r"^the upload client returns the upload id$"), client_ok)
        .then(
            None,
            re(r#"^the upload client fails with a refusal coded "(?<code>[a-z_]+)"$"#),
            client_refused_with_code,
        )
        .then(
            None,
            re(r"^the upload client fails with the store's status (?<status>\d+)$"),
            client_put_rejected,
        )
        .then(
            None,
            re(r"^the upload client's error shows no URL, signature or token$"),
            client_error_shows_no_secret,
        )
}
