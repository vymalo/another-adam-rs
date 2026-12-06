//! The seam through which a file goes **by reference** (`uploads/v1`) from a tool that holds it:
//! [`FileUploads`], and [`send_by_reference`], the one function that turns bytes into the artifact
//! that names them.
//!
//! The uploader itself ([`Uploader`](crate::Uploader)) needs the thread-tools grant a run's
//! context carries, and the thread-tools client lives in `adam-ui`, above this crate. So a tool
//! here (an MCP tool with `files: true`) and a tool of another crate (the coder's `share_file`, a
//! folder agent's `share_text`) reach it through this trait: `adam-ui` implements it over its
//! client, a test implements it with a double, and a process with no upload target puts none in
//! the [`McpPolicy`](crate::McpPolicy), which is what it did before.

use std::sync::Arc;

use adam_llm_agent::ToolCtx;
use adam_runtime::{Artifact, human_size};
use async_trait::async_trait;
use serde_json::{Map, Value};

use crate::upload::{UploadError, UploadRequest, Uploaded};

/// Where a file over the inline threshold goes (`uploads/v1`).
///
/// An implementation decides from the run's **context** (the keys the A2A backend puts there when a
/// message activated the extension and brought a thread-tools grant), so one value serves every run
/// of a process.
#[async_trait]
pub trait FileUploads: Send + Sync {
    /// The size over which a file goes by reference: the number the card is served under. A file
    /// of at most this many bytes (and at most [`MAX_ARTIFACT_FILE_BYTES`](adam_runtime::MAX_ARTIFACT_FILE_BYTES))
    /// stays inline.
    fn threshold(&self) -> u64;

    /// Whether the run whose context is `context` can send a file by reference: `Ok` with the most
    /// one file may be when the activating message said (`None`: the orchestrator checks when the
    /// slot is asked).
    ///
    /// # Errors
    ///
    /// A sentence for the model (no URL, no token): no message offered uploads, or the run has no
    /// usable grant.
    fn available(&self, context: &Map<String, Value>) -> Result<Option<u64>, String>;

    /// Send `bytes` to the bucket: ask for a slot, `PUT`, keep the id. The first failure ends it;
    /// the bytes go nowhere else.
    ///
    /// # Errors
    ///
    /// [`UploadError`]: the endpoint, the orchestrator's refusal or the bucket.
    async fn send(
        &self,
        context: &Map<String, Value>,
        request: &UploadRequest,
        bytes: Vec<u8>,
    ) -> Result<Uploaded, UploadError>;
}

/// A shared [`FileUploads`].
pub type DynFileUploads = Arc<dyn FileUploads>;

/// Send `bytes` by reference and make the artifact that names them ([`Artifact::upload_ref`]): a
/// progress line (the file's name and size, never a byte), the upload (given up when the run is
/// cancelled), and, for any refusal, a sentence the model reads. **Never** a fallback to inline:
/// the caller held a file too large for that.
///
/// The caller scrubs the bytes of a text file **before** it calls, so the hash, the size and the
/// object are the scrubbed file's.
///
/// # Errors
///
/// The sentence for the model: cancelled, refused by the orchestrator (its message and code), the
/// bucket's or the endpoint's failure, or a name the artifact refuses.
pub async fn send_by_reference(
    uploads: &dyn FileUploads,
    ctx: &ToolCtx,
    name: String,
    media_type: String,
    filename: String,
    bytes: Vec<u8>,
) -> Result<Artifact, String> {
    let request = UploadRequest::for_bytes(&filename, &media_type, &bytes);
    ctx.emit_progress(format!(
        "uploading {filename} ({})",
        human_size(bytes.len())
    ))
    .await;
    let uploaded = tokio::select! {
        biased;
        () = ctx.cancelled() => return Err("the upload was cancelled".to_owned()),
        done = uploads.send(ctx.context_map(), &request, bytes) => done,
    }
    .map_err(|e| {
        let why = match &e {
            UploadError::Refused { code, message } => format!("{message} ({code})"),
            other => other.to_string(),
        };
        format!(
            "`{filename}` was not uploaded, so it is not shared: {why}. It is too large to share \
             inline, so there is no other way to share it; make it smaller or tell the person"
        )
    })?;
    Artifact::upload_ref(name, media_type, filename, uploaded.upload_id).map_err(|e| e.to_string())
}
