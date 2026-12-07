//! What the agent has uploaded by reference in this process, by the SHA-256 of the bytes: the file
//! reference of `file-refs/v1` (`{fileId, mediaType, size, filename?}`) that an option of a question
//! carries as its attachment.
//!
//! The model names a file it shared by its SHA-256. The `fileId` of the contract is
//! `file-<thread>-<sha256>`, and the thread is in the `uploadId` the orchestrator issued for the
//! upload (the payload of that MAC names it, `docs/api/uploads-v1.md`): so only a file the agent
//! uploaded by reference has an id here. A file shared in any other way has none, and an attachment
//! of it is refused with a sentence the model can act on (the contract's open point, "Files an agent
//! made", is *unverified*: until it is settled, an agent attaches only files that have an id).

use adam_cell::Cell;
use adam_questions::FileRef;

/// The most files kept: the oldest is forgotten first.
#[cfg(any(feature = "thread-tools", test))]
pub(crate) const MAX_INDEXED_FILES: usize = 128;

/// The files the agent uploaded, newest last.
#[derive(Default)]
pub(crate) struct FileIndex {
    files: Cell<Vec<(String, FileRef)>>,
}

impl FileIndex {
    /// The file whose bytes have `sha256` (64 lower-case hexadecimal digits), if this process
    /// uploaded it.
    pub(crate) fn get(&self, sha256: &str) -> Option<FileRef> {
        self.files.read(|files| {
            files
                .iter()
                .rev()
                .find(|(hash, _)| hash == sha256)
                .map(|(_, file)| file.clone())
        })
    }

    /// Remember `file` under `sha256`; a file with the same hash is replaced, and past
    /// [`MAX_INDEXED_FILES`] the oldest goes. Only an upload fills the index, and uploads come with
    /// `thread-tools`.
    #[cfg(any(feature = "thread-tools", test))]
    pub(crate) fn put(&self, sha256: &str, file: FileRef) {
        self.files.with(|files| {
            files.retain(|(hash, _)| hash != sha256);
            files.push((sha256.to_owned(), file));
            if files.len() > MAX_INDEXED_FILES {
                files.remove(0);
            }
        });
    }

    /// Remember what an upload made: the file of `request` the orchestrator kept under `uploaded`.
    /// An id the orchestrator issued that does not read as the contract's (a thread, and the hash of
    /// this very file) is not remembered.
    #[cfg(feature = "thread-tools")]
    pub(crate) fn record(&self, request: &adam_mcp::UploadRequest, uploaded: &adam_mcp::Uploaded) {
        use base64::Engine as _;
        let Some(payload) = uploaded.upload_id.split('.').nth(1) else {
            return;
        };
        let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload) else {
            return;
        };
        let Ok(claims) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return;
        };
        let text = |key: &str| claims.get(key).and_then(serde_json::Value::as_str);
        let sha256 = request.sha256();
        let Some(thread) = text("t").filter(|t| {
            !t.is_empty() && t.bytes().all(|b| b.is_ascii_graphic()) && text("h") == Some(sha256)
        }) else {
            return;
        };
        let mut file = FileRef {
            file_id: format!("file-{thread}-{sha256}"),
            media_type: request.media_type().to_owned(),
            size: request.size(),
            filename: None,
        };
        if !request.filename().is_empty() {
            file.filename = Some(request.filename().to_owned());
        }
        self.put(sha256, file);
    }
}

impl std::fmt::Debug for FileIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileIndex")
            .field("files", &self.files.read(Vec::len))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(n: usize) -> FileRef {
        FileRef {
            file_id: format!("file-t-{n}"),
            media_type: "image/png".into(),
            size: 1,
            filename: None,
        }
    }

    #[test]
    fn a_hash_finds_its_file_and_a_new_upload_of_it_replaces_the_old() {
        let index = FileIndex::default();
        assert_eq!(index.get("a"), None);
        index.put("a", file(1));
        index.put("a", file(2));
        assert_eq!(index.get("a"), Some(file(2)));
    }

    #[test]
    fn the_oldest_file_goes_past_the_cap() {
        let index = FileIndex::default();
        for n in 0..=MAX_INDEXED_FILES {
            index.put(&n.to_string(), file(n));
        }
        assert_eq!(index.get("0"), None);
        assert_eq!(index.get("1"), Some(file(1)));
        assert!(index.get(&MAX_INDEXED_FILES.to_string()).is_some());
    }

    #[cfg(feature = "thread-tools")]
    #[test]
    fn an_upload_id_names_the_thread_of_the_file() {
        use base64::Engine as _;
        let bytes = b"hello";
        let request = adam_mcp::UploadRequest::for_bytes("a.png", "image/png", bytes);
        let sha = request.sha256().to_owned();
        let payload = serde_json::json!({"t": "thr1", "j": "job", "h": sha, "s": 5, "m": "image/png", "e": 1});
        let id = format!(
            "k1.{}.mac",
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.to_string())
        );
        let uploaded = adam_mcp::Uploaded {
            upload_id: id,
            expires_at: "2026-12-07T00:00:00Z".into(),
        };
        let index = FileIndex::default();
        index.record(&request, &uploaded);
        let got = index.get(&sha).unwrap();
        assert_eq!(got.file_id, format!("file-thr1-{sha}"));
        assert_eq!(got.media_type, "image/png");
        assert_eq!(got.size, 5);
        assert_eq!(got.filename.as_deref(), Some("a.png"));
        // An id for another file, or one that is no id, remembers nothing.
        let other = adam_mcp::UploadRequest::for_bytes("b.png", "image/png", b"other");
        index.record(&other, &uploaded);
        assert_eq!(index.get(other.sha256()), None);
        index.record(
            &request,
            &adam_mcp::Uploaded {
                upload_id: "nonsense".into(),
                expires_at: String::new(),
            },
        );
    }
}
