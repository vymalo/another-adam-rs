# A file named by id

A model message may hold `ContentPart::File(FileRef { file_id, media_type, name })`: no byte, link or path. The model gateway
reads the file by id, for the person's own account only. The [inbound conversion](file-ref.md) builds it.

| Client | What it does with a file part |
|---|---|
| Responses | an image type is `{"type":"input_image","file_id":...}`; any other type is `{"type":"input_file","file_id":...,"filename":...}` |
| Chat completions, Messages | refuses the request before any call, class `Invalid`; never drops the file |

- `filename` is the name cleaned to letters, digits, `.`, `_`, `-`, at most 64 characters; left out when nothing remains.
- A gateway refusal with a code starting `input_file_`, or any `4xx`, is class `Invalid` and not retried.
- A training export writes `[file]` for a file part, never its id, name or bytes.
