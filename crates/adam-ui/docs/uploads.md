# adam-ui: uploads (`uploads/v1`, feature `thread-tools`)

## The agent's side

`Ui::upload_access(&context)` says whether the run may upload, and the most one file may be, or gives the model a
sentence. It may when the latest message activated the extension (`vymalo.uploads`) and the run holds a usable
thread-tools grant. `Ui::upload(&access, &request, bytes)` asks the grant's endpoint for a slot and `PUT`s the bytes
(`adam_mcp::Uploader`). Types: `UploadAccess`, `UploadRequest`, `Uploaded`, `UploadError`. The grant's token and the
slot URL are in no `Debug` and no error. Tests: `tests/uploads.rs`.

## One implementation for every tool that holds a file

`Ui::uploads(threshold) -> UiUploads` (an `adam_mcp::FileUploads`) sends a file by reference over the run's grant.
The coder's `share_file`, a folder agent's `share_text` and a `files: true` MCP result all use it. Hand it to
`McpPolicy::file_uploads`.

`Ui::share_text(uploads) -> ShareText` (`SHARE_TEXT`) is `share_text { name, content | output_id, media_type? }`. It
gives the person a **text file** (`text/plain`, `text/markdown`, `text/csv`, `application/json`): inline within the
threshold, by reference above it. It is refused, never inline, when no message activated the extension or the run
has no grant. Secrets the process hides are scrubbed before the hash.

It is **not** in `Ui::tools()`, which stays at six tools. Register it on an agent that should have it; `adam-agent`
does when a folder's `tools:` names `share_text`. Tests: `tests/share_text.rs`.
