# Features

Errors are `adam_workspace::WorkspaceError`, classified by `adam_error::Classify`: HTTP 429 and a 403 that
GitHub marks as a rate limit are `RateLimited` (with `retry_after`), 5xx and transport failures are
`Transient`. No message, source, `Debug` output or log line carries a token or a JWT.

```rust,no_run
# fn demo() -> Result<(), adam_workspace::WorkspaceError> {
use std::sync::Arc;
use adam_code_host_github::GitHub;
use adam_workspace::StaticToken;

let host = GitHub::new(Arc::new(StaticToken::from_env("GITHUB_TOKEN")?))?;
# let _ = host;
# Ok(()) }
```

## Features

| Feature | Default | What it adds |
|---|---|---|
| `test-util` | off | `testing::TestAppKey` for the tests of crates that use this one |

Dependencies of note: `reqwest` (with `rustls`) and `aws-lc-rs` (signs the JWT), which is why this is a crate of
its own.

## Environment variables

None are read here. The coder reads `GITHUB_TOKEN`, `GITHUB_APP_ID`, `GITHUB_APP_PRIVATE_KEY_PATH` and the
installation settings, and passes the values in (see [`adam-coder`](../../adam-coder/README.md)). The test
`wiremock_compose` reads `ADAM_TEST_MOCK_GITHUB_URL`.
