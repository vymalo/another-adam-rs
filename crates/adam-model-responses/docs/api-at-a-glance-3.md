# API at a glance (3)

| `.with_extra_roots(&ExtraRoots)` | `MODEL_CA_FILE` roots, beside the defaults |
| `.with_batch(BatchOptions)`, `.batch_options()` | OpenAI Batch for a `ModelRequest::urgency` of `Bulk` (below), **off until called**; `BatchOptions::default()` posts to `/v1/responses` |
| `.with_mixed_batches(MixOptions)`, `verify_upload` | several runs' `Bulk` calls in one batch, **off until called** (*Mixed batches*, below); `verify_upload` is a verifier's first check of such an upload |
| `.with_background_window(BackgroundWindow)`, `.with_polling(Polling)` | background mode for a `ModelRequest::urgency` of `Deferred` (below), **off until the window is given** (`Soonest`, `TwoHours`, `EightHours`), and the poll backoff, deadline and retries. `.background_window()` reads it |
| `PROVIDER` | `"openai"`: the vendor, as the chat client says it |
| `ResponsesConfigError` | `= adam_model_http::HttpConfigError` |

```rust
use std::sync::Arc;
use adam_model::DynModel;
use adam_model_responses::{ResponsesClient, ResponsesConfig};
use secrecy::SecretString;

let model: DynModel = Arc::new(ResponsesClient::new(ResponsesConfig::new(
    "https://gateway.example.com/v1",
    SecretString::from("sk-..."),
))?);
```
