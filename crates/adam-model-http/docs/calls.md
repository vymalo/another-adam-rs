# adam-model-http: other calls

Each uses the same credentials, signing, `401` retry and status mapping as `post`.

| Call | What |
|---|---|
| `request(Method, suffix, Post)` | `Get` or `Post` on the URL plus `suffix` (`/resp_1`, `/resp_1/cancel`, `/resp_1?stream=true&starting_after=7`). A `Get` sends no body. The caller checks any id in `suffix` |
| `request_at(Method, path, content_type, Post)` | another resource of the same API. `path` follows the **base URL** (`/files`, `/batches/b/cancel`), not the endpoint's own path. The body goes as `content_type`, for example multipart. Added for OpenAI Batch (ADR 0098 D4) |
| `signature_headers_at(Method, target, Post)` | the person's headers for a call that is **not sent**: a proof that travels in a file, as in a mixed batch (ADR 0098 D11). Never a token. An empty list means the provider has no pair for the run |

`adam_model_http::batch` is the wire-independent half of a provider batch (ADR 0098 D12): multipart upload, create, state mapping, line pick by `custom_id`, cancel and caps. `adam-model-responses` and `adam-model-openai` use it.

`HttpConfigError` (`Invalid`; the HTTP client is `Internal`) includes `UnsupportedWire`, a `MODEL_WIRE` no client is built for. `ExtraRoots` reads the PEM roots of `MODEL_CA_FILE` and refuses a file over `MAX_CA_FILE_BYTES` (1 MiB) unread.
