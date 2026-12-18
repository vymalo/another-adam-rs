# Large files by reference (`uploads/v1`)

A file over the inline threshold goes to the conversation's file store, not into the run. The threshold is `limits.max_inline_upload_bytes` in the folder, else `UPLOADS_INLINE_MAX_BYTES`, else 10 MiB (`WorkerParts::inline_upload_threshold`).

- It applies to a `files: true` result (up to 256 MiB; inline stays 4 MiB) and to text the agent gives with `share_text`. `share_text` is opt-in: list it in the folder's `tools:`. It takes `name` and `content`, or the `output_id` of a kept output.
- It needs a message that activated `uploads/v1` and a thread-tools grant. Without them the file is refused with a sentence, never inlined. A deployment that never activates the extension behaves as before.
- `WorkerParts` has the field `inline_upload_threshold`: a struct literal needs it (`adam_service::inline_upload_threshold`).

Back to [adam-agent](../README.md).
