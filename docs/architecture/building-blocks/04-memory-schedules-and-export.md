# Memory, sessions, schedules and export

| Crate | What it is |
|---|---|
| `adam-memory` | L1: the self-improvement memory, a folder of plain files. L2 `Memory`: lessons that held across L1 scopes, shared across sessions. Holds the promotion rule. |
| `adam-memory-redis` | L2 `Memory` on Redis. |
| `adam-memory-a2a` | `A2aPass`: a promotion pass judged by another A2A agent. Apart, so the memory port names no A2A type. |
| `adam-session-link` | `SessionLink`: one session messages another session of the same person. It holds no key; the host injects a signer and a verifier. |
| `adam-questions` | Types and checks of the `questions/v1` extension, with shared vectors. Pure; builds for `wasm32-unknown-unknown`, iOS and Android. |
| `adam-person` | The check of who a message was sent for (`identity/v1`): the signed assertion, cached keys, the gate. |
| `adam-schedule` | A folder's schedules, which are parked runs (ADR 0060): due times, firing ids, `<agent>/adam.schedule`, `reconcile`. Binaries run it as the `schedules` component; `adam-engine` reconciles once at `start`. |
| `adam-export` | Runs as training records (ADR 0087): JSON Lines in the chat shape, from `RunSource`s to a `RecordSink`; the `export` subcommand runs it ([how-to](../../how-to/export-runs-for-training.md)). |
