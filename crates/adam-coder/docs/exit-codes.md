# Errors and exit codes

A failure ends the process with one JSON log line, `adam-coder failed` (fields `error`, the scrubbed
cause chain, and `code`). The code comes from walking the `anyhow` chain outside in and taking the first
typed match (`src/exit.rs`, over `adam_service::exit_code_with`).

| Code | Meaning | Root cause |
|---|---|---|
| 0 | clean shutdown (SIGTERM, Ctrl-C) | none |
| 78 | configuration; do not restart | `ConfigError`, or an `Invalid` store, OpenAI-config, workspace or runtime error |
| 69 | a dependency is unreachable; restart later | a `Transient`, `RateLimited` or `Conflict` one of those, such as Postgres at boot (an MCP server that is down too) |
| 71 | the OS refused | an `io::Error` with no typed error above it, such as a listener that cannot bind |
| 70 | internal | `HostError` (a component stopped or panicked), a panicked task, `Corrupt` or `Internal` |
| 1 | anything else | `NotFound`, `Rejected`, `Unauthenticated`, an untyped error |

Values are BSD `sysexits.h`'s, unverified. Because the walk goes outside in, an unreachable Postgres is 69
although an `io::Error` is at the bottom.

`ConfigError` is `Invalid`: it lists every problem and never a secret. A tool failure reaching the model
becomes `Transient` when retryable and `Permanent` otherwise, the chain printed once and scrubbed.
See [`adam-error`](../../adam-error/README.md).
