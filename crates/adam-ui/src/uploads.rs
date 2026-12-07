//! [`UiUploads`]: `uploads/v1` for the tools that hold a file, over the thread-tools client of one
//! [`Ui`](crate::Ui). It is the `adam-mcp` seam ([`FileUploads`]) in one implementation, so the
//! coder's `share_file`, a folder agent's `share_text` and a `files: true` MCP result send a file by
//! reference the same way.

use std::sync::Arc;

use adam_mcp::{FileUploads, UploadError, UploadRequest, Uploaded};
use async_trait::async_trait;
use serde_json::{Map, Value};

use crate::thread_tools::ThreadToolsClient;

/// What a [`Ui`](crate::Ui) without a thread-tools client says: the run can never upload.
const NO_THREAD_TOOLS: &str = "this agent has no thread tools";

/// Sends a file by reference through the run's thread-tools grant, when a message of the
/// conversation activated `uploads/v1`. Made by [`Ui::uploads`](crate::Ui::uploads).
#[derive(Clone)]
pub struct UiUploads {
    client: Option<Arc<ThreadToolsClient>>,
    files: Arc<crate::files::FileIndex>,
    threshold: u64,
}

impl std::fmt::Debug for UiUploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiUploads")
            .field("threshold", &self.threshold)
            .finish_non_exhaustive()
    }
}

impl UiUploads {
    pub(crate) fn new(
        client: Option<Arc<ThreadToolsClient>>,
        files: Arc<crate::files::FileIndex>,
        threshold: u64,
    ) -> Self {
        Self {
            client,
            files,
            threshold,
        }
    }
}

#[async_trait]
impl FileUploads for UiUploads {
    fn threshold(&self) -> u64 {
        self.threshold
    }

    fn available(&self, context: &Map<String, Value>) -> Result<Option<u64>, String> {
        match &self.client {
            Some(client) => client.upload_access(context).map(|a| a.max_bytes()),
            None => Err(NO_THREAD_TOOLS.to_owned()),
        }
    }

    async fn send(
        &self,
        context: &Map<String, Value>,
        request: &UploadRequest,
        bytes: Vec<u8>,
    ) -> Result<Uploaded, UploadError> {
        let Some(client) = &self.client else {
            return Err(UploadError::BadSlot(NO_THREAD_TOOLS.to_owned()));
        };
        let access = client
            .upload_access(context)
            .map_err(UploadError::BadSlot)?;
        let uploaded = client.upload(&access, request, bytes).await?;
        self.files.record(request, &uploaded);
        Ok(uploaded)
    }
}
