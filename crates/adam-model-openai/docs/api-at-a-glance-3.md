# API at a glance (3)

| `OpenAiConfigError` | `= adam_model_http::HttpConfigError`: invalid configuration: `InvalidBaseUrl`, `InvalidHeader`, `InvalidApiKey`, `ReservedBodyKey`, `InvalidCaFile { reason, source }`, `CaFileTooLarge { limit }` (a file over `MAX_CA_FILE_BYTES`, 1 MiB, not read past it), `CredentialHeader` (an `extra_headers` entry named `authorization` or `proxy-authorization`), `Client`; the last four are new and the enum is `#[non_exhaustive]`; see *Errors* |

```rust
use std::sync::Arc;
use adam_model::DynModel;
use adam_model_openai::{OpenAiCompatible, OpenAiConfig};
use secrecy::SecretString;

let model: DynModel = Arc::new(OpenAiCompatible::new(OpenAiConfig::new(
    "https://gateway.example.com/v1",
    SecretString::from("sk-..."),
))?);
```

Behaviour (details in the crate docs, `src/lib.rs`):
