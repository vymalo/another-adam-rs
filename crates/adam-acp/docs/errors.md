# Errors

`adam-acp-fake-agent` (`src/bin/adam-acp-fake-agent.rs`) is a scripted ACP
agent for tests, not for production. Build it with
`cargo build -p adam-acp --bin adam-acp-fake-agent`
(`target/<profile>/adam-acp-fake-agent`). Scenarios are chosen with
`FAKE_ACP_SCENARIO` (`script`, `slow`, `stubborn`, `crash`, `write-file`,
`hang-init`, `garbage-stdout`, `prompt-error`, `session-error`, `stop-reason`,
`crash-once`); the table of scenarios and the `FAKE_ACP_*` variables each one
reads is in the binary's module docs.

## Errors

`AcpError` implements `adam_error::Classify` (see
[`adam-error`](../../adam-error/README.md)).

| Variant | Class |
|---|---|
| `Exited`, `Timeout` | `Transient` |
| `AuthRequired` | `Unauthenticated` |
| `Config`, `Rpc` with code `-32602` | `Invalid` |
| `Protocol` | `Corrupt` |
| `TurnInProgress`, `Closed` | `Rejected` |
| `Spawn`, any other `Rpc` | `Internal` |
