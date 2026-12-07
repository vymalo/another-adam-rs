//! `share_text`, a folder agent's tool for a text file: inline under the `uploads/v1` threshold, by
//! reference over it, and refused (never inline) when the run cannot upload. Over the real
//! thread-tools client, a thread-tools server and a bucket.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::collections::BTreeMap;
use std::sync::Arc;

use adam_a2a_runtime::{CONTEXT_THREAD_TOOLS, CONTEXT_UPLOADS};
use adam_llm_agent::{Tool, ToolCtx, ToolOutput};
use adam_mcp::{McpPolicy, REQUEST_UPLOAD, UploadRequest};
use adam_mcp_testkit::ThreadToolsServer;
use adam_runtime::{CollectingSink, upload_ref_of};
use adam_ui::{SHARE_TEXT, ShareText, Ui};
use serde_json::{Map, json};
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

const TOKEN: &str = "thread-token-77ab";
const UPLOAD_ID: &str = "k1.cGF5bG9hZA.mac";
const SIGNATURE: &str = "X-Amz-Signature=sigsecret99";

struct Rig {
    thread: ThreadToolsServer,
    bucket: MockServer,
    tool: ShareText,
}

impl Rig {
    async fn new(threshold: u64) -> Self {
        let thread = ThreadToolsServer::start(&[TOKEN]).await;
        let bucket = MockServer::start().await;
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(200))
            .mount(&bucket)
            .await;
        let ui = Ui::new(McpPolicy::default());
        let tool = ui.share_text(ui.uploads(threshold));
        Self {
            thread,
            bucket,
            tool,
        }
    }

    fn slot_for(&self, bytes: &[u8], filename: &str, media_type: &str) {
        let request = UploadRequest::for_bytes(filename, media_type, bytes);
        self.thread.set_structured_answer(
            REQUEST_UPLOAD,
            json!({
                "uploadId": UPLOAD_ID,
                "url": format!("{}/o/{}?X-Amz-Expires=300&{SIGNATURE}", self.bucket.uri(), request.sha256()),
                "method": "PUT",
                "headers": {"content-type": media_type},
                "expiresAt": "2099-01-01T00:00:00Z"
            }),
            false,
        );
    }

    fn ctx(&self, activated: bool) -> ToolCtx {
        let mut context = Map::new();
        context.insert(
            CONTEXT_THREAD_TOOLS.to_owned(),
            json!({"url": self.thread.url("t1"), "token": TOKEN, "expiresAt": "2099-01-01T00:00:00Z"}),
        );
        if activated {
            context.insert(
                CONTEXT_UPLOADS.to_owned(),
                json!({"maxBytes": 1_073_741_824u64}),
            );
        }
        ToolCtx::detached(SHARE_TEXT, "call-1", Arc::new(CollectingSink::new()))
            .with_context(context)
    }

    async fn puts(&self) -> Vec<Vec<u8>> {
        self.bucket
            .received_requests()
            .await
            .unwrap()
            .into_iter()
            .filter(|r| r.method.as_str() == "PUT")
            .map(|r| r.body)
            .collect()
    }
}

fn text_of(len: usize) -> String {
    let mut text = "UPLOADED-BYTES-MARKER ".to_owned();
    while text.len() < len {
        text.push_str("lorem ipsum dolor sit amet ");
    }
    text.truncate(len);
    text
}

fn everything(out: &ToolOutput) -> String {
    format!(
        "{} {}",
        out.content,
        serde_json::to_string(&out.artifacts).unwrap()
    )
}

#[tokio::test]
async fn a_file_within_the_threshold_is_the_inline_artifact_and_asks_for_no_slot() {
    let rig = Rig::new(2000).await;
    let body = text_of(2000);
    let out = rig
        .tool
        .call(&rig.ctx(true), json!({"name": "notes.md", "content": body}))
        .await
        .unwrap();
    assert!(!out.is_error, "{}", out.content);
    let file = out.artifacts[0].file.as_ref().expect("inline bytes");
    assert_eq!(file.filename, "notes.md");
    assert_eq!(file.bytes, body.as_bytes());
    assert_eq!(out.artifacts[0].mime_type.as_deref(), Some("text/markdown"));
    assert!(rig.thread.calls().is_empty());
    assert!(rig.puts().await.is_empty());
}

#[tokio::test]
async fn a_file_over_the_threshold_goes_by_reference_with_no_bytes_in_the_result() {
    let rig = Rig::new(2000).await;
    let body = text_of(2001);
    rig.slot_for(body.as_bytes(), "report.csv", "text/csv");
    let out = rig
        .tool
        .call(
            &rig.ctx(true),
            json!({"name": "report.csv", "content": body}),
        )
        .await
        .unwrap();
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(rig.puts().await, vec![body.clone().into_bytes()]);
    let artifact = &out.artifacts[0];
    assert!(artifact.file.is_none());
    let upload = upload_ref_of(artifact.mime_type.as_deref(), &artifact.data).unwrap();
    assert_eq!(upload.upload_id, UPLOAD_ID);
    assert_eq!(upload.filename, "report.csv");
    assert_eq!(upload.media_type, "text/csv");
    // What the model, the step and the journal hold has none of the file, nor of the slot.
    let shown = everything(&out);
    assert!(!shown.contains("UPLOADED-BYTES-MARKER"), "{shown}");
    assert!(
        !shown.contains("sigsecret99") && !shown.contains(TOKEN),
        "{shown}"
    );
    assert!(out.content.contains("by upload"), "{}", out.content);
}

#[tokio::test]
async fn without_an_upload_target_a_file_over_the_threshold_is_refused_and_never_inlined() {
    let rig = Rig::new(2000).await;
    let body = text_of(2001);
    // No message of the conversation activated `uploads/v1`.
    let out = rig
        .tool
        .call(
            &rig.ctx(false),
            json!({"name": "report.txt", "content": body}),
        )
        .await
        .unwrap();
    assert!(out.is_error);
    assert!(out.artifacts.is_empty());
    assert!(
        out.content.contains("uploads are not available"),
        "{}",
        out.content
    );
    assert!(!everything(&out).contains("UPLOADED-BYTES-MARKER"));
    // The same run still shares a small one inline.
    let small = rig
        .tool
        .call(
            &rig.ctx(false),
            json!({"name": "small.txt", "content": "hello"}),
        )
        .await
        .unwrap();
    assert!(small.artifacts[0].file.is_some());
    assert!(rig.thread.calls().is_empty());
}

#[tokio::test]
async fn a_kept_output_can_be_shared_by_its_id() {
    let rig = Rig::new(100).await;
    let body = text_of(500);
    rig.slot_for(body.as_bytes(), "log.txt", "text/plain");
    let id = "o-0123456789abcdef";
    let kept = Arc::new(BTreeMap::from([(id.to_owned(), body.clone())]));
    let ctx = rig.ctx(true).with_kept(10_000, kept);
    let out = rig
        .tool
        .call(&ctx, json!({"name": "log.txt", "output_id": id}))
        .await
        .unwrap();
    assert!(!out.is_error, "{}", out.content);
    assert_eq!(rig.puts().await, vec![body.into_bytes()]);
    let missing = rig
        .tool
        .call(
            &ctx,
            json!({"name": "log.txt", "output_id": "o-ffffffffffffffff"}),
        )
        .await
        .unwrap();
    assert!(missing.is_error);
}

#[tokio::test]
async fn the_arguments_are_checked() {
    let rig = Rig::new(2000).await;
    let ctx = rig.ctx(true);
    for args in [
        json!({"name": "a.txt"}),
        json!({"name": "a.txt", "content": "x", "output_id": "o-0123456789abcdef"}),
        json!({"name": "///", "content": "x"}),
        json!({"name": "a.html", "content": "x", "media_type": "text/html"}),
        json!({"name": "a.txt", "content": ""}),
    ] {
        let out = rig.tool.call(&ctx, args.clone()).await.unwrap();
        assert!(out.is_error, "{args}: {}", out.content);
        assert!(out.artifacts.is_empty());
    }
}

#[test]
fn it_is_not_among_the_default_tools() {
    let ui = Ui::embedded();
    assert!(ui.tools().get(SHARE_TEXT).is_none());
}
