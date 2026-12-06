//! A file of a `files: true` result over the inline threshold goes by reference (`uploads/v1`),
//! through the [`FileUploads`] the policy carries; with none, or when the run cannot upload, it is
//! never put inline past the threshold.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use adam_cell::Cell;

use adam_mcp::{Env, FileUploads, McpPolicy, McpServers, UploadError, UploadRequest, Uploaded};
use adam_mcp_testkit::TestHttpServer;
use async_trait::async_trait;
use common::{call, http_config};
use serde_json::{Map, Value, json};

/// A double: what the run may do, and what was sent.
struct Fake {
    threshold: u64,
    available: Result<Option<u64>, String>,
    refuse: bool,
    sent: Cell<Vec<(UploadRequest, usize)>>,
}

impl Fake {
    fn new(threshold: u64, available: Result<Option<u64>, String>) -> Arc<Self> {
        Arc::new(Self {
            threshold,
            available,
            refuse: false,
            sent: Cell::new(Vec::new()),
        })
    }

    fn sent(&self) -> Vec<(UploadRequest, usize)> {
        self.sent.read(Vec::clone)
    }
}

#[async_trait]
impl FileUploads for Fake {
    fn threshold(&self) -> u64 {
        self.threshold
    }

    fn available(&self, _context: &Map<String, Value>) -> Result<Option<u64>, String> {
        self.available.clone()
    }

    async fn send(
        &self,
        _context: &Map<String, Value>,
        request: &UploadRequest,
        bytes: Vec<u8>,
    ) -> Result<Uploaded, UploadError> {
        if self.refuse {
            return Err(UploadError::Refused {
                code: "over_limit".to_owned(),
                message: "too big for this thread".to_owned(),
            });
        }
        self.sent
            .with(|sent| sent.push((request.clone(), bytes.len())));
        Ok(Uploaded {
            upload_id: "k1.cGF5.mac".to_owned(),
            expires_at: "2099-01-01T00:00:00Z".to_owned(),
        })
    }
}

async fn connect(uploads: Option<Arc<Fake>>, server: &TestHttpServer) -> McpServers {
    let policy = match uploads {
        Some(uploads) => McpPolicy::default().file_uploads(uploads),
        None => McpPolicy::default(),
    };
    McpServers::connect(
        &http_config("browser", &server.url(), r#""files": true"#),
        &Env::new(),
        &policy,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_file_over_the_threshold_goes_by_reference_and_one_under_it_stays_inline() {
    let server = TestHttpServer::start(None).await;
    let fake = Fake::new(1000, Ok(None));
    let servers = connect(Some(fake.clone()), &server).await;
    let tools = servers.tools();

    // 5000 bytes: over the threshold (and under the 4 MiB an artifact holds).
    let big = call(&tools, "browser__png", json!({"bytes": 5000})).await;
    assert!(!big.is_error, "{}", big.content);
    assert_eq!(big.artifacts.len(), 1);
    let artifact = &big.artifacts[0];
    assert!(artifact.file.is_none(), "no bytes in the artifact");
    let upload =
        adam_runtime::upload_ref_of(artifact.mime_type.as_deref(), &artifact.data).unwrap();
    assert_eq!(upload.upload_id, "k1.cGF5.mac");
    assert_eq!(upload.media_type, "image/png");
    assert!(upload.filename.starts_with("png-") && upload.filename.ends_with(".png"));
    assert!(big.content.contains("by upload"), "{}", big.content);
    assert!(
        !big.content.contains("k1.cGF5"),
        "the id is not for the model"
    );
    let sent = fake.sent();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1, 5000);
    // Nothing of the file is in what the model reads or in the artifact's JSON.
    assert!(
        !artifact.data.to_string().contains("iVBOR"),
        "{}",
        artifact.data
    );

    // The 67-byte screenshot of the test server: inline, as ever.
    let shot = call(&tools, "browser__screenshot", json!({})).await;
    assert!(shot.artifacts[0].file.is_some());
    assert_eq!(fake.sent().len(), 1, "an inline file is not sent");
    servers.shutdown().await;
}

#[tokio::test]
async fn a_file_over_4_mib_goes_by_reference_when_the_run_can() {
    let server = TestHttpServer::start(None).await;
    let fake = Fake::new(adam_runtime::MAX_ARTIFACT_FILE_BYTES as u64 * 2, Ok(None));
    let servers = connect(Some(fake.clone()), &server).await;
    let big = call(
        &servers.tools(),
        "browser__png",
        json!({"bytes": adam_runtime::MAX_ARTIFACT_FILE_BYTES + 1}),
    )
    .await;
    // The threshold is 8 MiB: a 4 MiB + 1 file is over what an artifact holds, and that is by
    // reference too, never refused for its size.
    assert!(!big.is_error, "{}", big.content);
    assert!(big.artifacts[0].file.is_none());
    assert_eq!(fake.sent()[0].1, adam_runtime::MAX_ARTIFACT_FILE_BYTES + 1);
    servers.shutdown().await;
}

/// No uploader in the policy: what it always did (inline up to 4 MiB, refused past it).
#[tokio::test]
async fn with_no_upload_target_a_file_stays_inline_up_to_4_mib() {
    let server = TestHttpServer::start(None).await;
    let servers = connect(None, &server).await;
    let tools = servers.tools();
    let mid = call(&tools, "browser__png", json!({"bytes": 5000})).await;
    assert!(mid.artifacts[0].file.is_some());
    let big = call(
        &tools,
        "browser__png",
        json!({"bytes": adam_runtime::MAX_ARTIFACT_FILE_BYTES + 1}),
    )
    .await;
    assert!(big.is_error);
    assert!(big.artifacts.is_empty());
    assert!(
        big.content.contains("over the limit of 4194304 bytes"),
        "{}",
        big.content
    );
    servers.shutdown().await;
}

/// An uploader the run cannot use (no message activated `uploads/v1`): a file over a threshold under
/// 4 MiB is refused with the reason, never inlined; with the default threshold the 4 MiB rule is
/// the only one.
#[tokio::test]
async fn a_run_that_cannot_upload_refuses_a_file_over_the_threshold_and_never_inlines_it() {
    let server = TestHttpServer::start(None).await;
    let why = "no message of this conversation offered uploads".to_owned();
    let fake = Fake::new(1000, Err(why.clone()));
    let servers = connect(Some(fake.clone()), &server).await;
    let tools = servers.tools();
    let big = call(&tools, "browser__png", json!({"bytes": 5000})).await;
    assert!(big.is_error);
    assert!(big.artifacts.is_empty(), "never inline past the threshold");
    assert!(
        big.content.contains("uploads are not available"),
        "{}",
        big.content
    );
    assert!(big.content.contains(&why), "{}", big.content);
    assert!(fake.sent().is_empty());
    // Under the threshold nothing changes.
    let shot = call(&tools, "browser__screenshot", json!({})).await;
    assert!(shot.artifacts[0].file.is_some());
    servers.shutdown().await;

    // With a threshold of 4 MiB or more, a file between the two is inline, as today.
    let default = Fake::new(10 * 1024 * 1024, Err(why));
    let servers = connect(Some(default), &server).await;
    let mid = call(&servers.tools(), "browser__png", json!({"bytes": 5000})).await;
    assert!(mid.artifacts[0].file.is_some());
    servers.shutdown().await;
}

#[tokio::test]
async fn a_refused_upload_is_an_error_result_and_never_an_inline_file() {
    let server = TestHttpServer::start(None).await;
    let mut fake = Fake::new(1000, Ok(None));
    Arc::get_mut(&mut fake).unwrap().refuse = true;
    let servers = connect(Some(fake), &server).await;
    let big = call(&servers.tools(), "browser__png", json!({"bytes": 5000})).await;
    assert!(big.is_error);
    assert!(big.artifacts.is_empty());
    assert!(
        big.content.contains("too big for this thread (over_limit)"),
        "{}",
        big.content
    );
    assert!(big.content.contains("was not uploaded"), "{}", big.content);
    servers.shutdown().await;
}

#[tokio::test]
async fn more_than_the_orchestrators_limit_is_refused_before_anything_is_sent() {
    let server = TestHttpServer::start(None).await;
    let fake = Fake::new(1000, Ok(Some(2000)));
    let servers = connect(Some(fake.clone()), &server).await;
    let big = call(&servers.tools(), "browser__png", json!({"bytes": 5000})).await;
    assert!(big.is_error);
    assert!(
        big.content.contains("over the 2000 bytes an upload may be"),
        "{}",
        big.content
    );
    assert!(fake.sent().is_empty());
    servers.shutdown().await;
}
