# Governance and support blocks

The crates that limit what a run may use, configure and observe a process, extend the loop, keep memory, and move runs in and out. The concepts behind them are in [cross-cutting concepts](08-crosscutting-concepts.md).

## Resource governance

| Crate | What it is | Used by |
|---|---|---|
| [`adam-budget`](../../crates/adam-budget/README.md) | The `Budget`, the `Pool`s, the `Admission` port and the `Permit`. A pure crate with no I/O. | `adam-llm-agent`, `adam-assembly`, `adam-agent-fs`, `adam-code-tools`, `adam-workspace`, `adam-service`, `adam-coder`, `adam-engine` |
| [`adam-admission-local`](../../crates/adam-admission-local/README.md) | `LocalAdmission`: one process, a semaphore per pool and per conversation, one token bucket. | `adam-coder`, `adam-code-tools`, `adam-engine` |
| [`adam-device-state`](../../crates/adam-device-state/README.md) | The `DeviceState` port: four readings a host pushes about its own machine, and `FakeDevice`. | `adam-budget` (`Throttled`), `adam-engine` |
| [`adam-confine`](../../crates/adam-confine/README.md) | The Unix backends of the `Confine` port: `Rlimits` and `SystemdScope`. | `adam-code-tools`, `adam-coder` |

[Admission and confine](08a-resource-governance.md) say what holds.

## Configuration, telemetry and extension

| Crate | What it is | Used by |
|---|---|---|
| [`adam-config`](../../crates/adam-config/README.md) | The loader: an optional YAML or JSON file, the environment over it, and references for secrets. It knows no setting; each binary gives it a table of keys. | `adam-service`, `adam-coder`, `adam-agent` |
| [`adam-otel`](../../crates/adam-otel/README.md) | OTLP/HTTP spans, metrics and logs, off unless an endpoint is set, with a closed set of labels. | `adam-runtime`, `adam-llm-agent`, `adam-service`, `adam-coder`, `adam-agent`, `adam-egress`, `adam-git-sandbox` |
| [`adam-plugin`](../../crates/adam-plugin/README.md) | The vocabulary of the hooks around the agent loop: `Plugin`, `Decision`, `HookSet`, custom events. It depends on neither the loop nor the runtime. | `adam-runtime`, `adam-llm-agent`, `adam-assembly`, `adam-hook-exec`, `adam-service` |
| [`adam-hook-exec`](../../crates/adam-hook-exec/README.md) | The `adam-hooks/1` adapter: a program on stdio behind the `Plugin` trait, so an operator adds a policy without a build. The wire is [the hooks protocol](../reference/hooks-protocol.md). | `adam-service`, `adam-coder`, `adam-agent` |

[Configuration, secrets and telemetry](08b-configuration-secrets-and-telemetry.md) and [plugins and hooks](08-crosscutting-concepts.md#plugins-and-hooks) say what holds.

## Memory, sessions and questions

| Crate | What it is | Used by |
|---|---|---|
| [`adam-memory`](../../crates/adam-memory/README.md) | The two memories. L1 is the self-improvement memory next to the agent, a folder of plain files. L2 is `Memory`: lessons that held across L1 scopes, shared across sessions. It also holds the promotion rule. | `adam-llm-agent`, `adam-schedule`, `adam-service`, `adam-coder`, `adam-agent`, the stores (feature `memory`) |
| [`adam-memory-redis`](../../crates/adam-memory-redis/README.md) | L2 `Memory` on Redis. | `adam-service`, `adam-coder`, `adam-agent` |
| [`adam-memory-a2a`](../../crates/adam-memory-a2a/README.md) | `A2aPass`: a promotion pass whose judge is another agent that speaks A2A. It lives apart so the memory port names no A2A type. | `adam-coder`, `adam-agent` |
| [`adam-session-link`](../../crates/adam-session-link/README.md) | The `SessionLink` port: one session sends a message to another session of the same person. It holds no key; the host injects a signer and a verifier. | `adam-runtime`, `adam-llm-agent` |
| [`adam-questions`](../../crates/adam-questions/README.md) | The types and checks of the `questions/v1` A2A extension, with shared test vectors. Pure; builds for `wasm32-unknown-unknown`, iOS and Android. | `adam-ui`, `adam-engine` |
| [`adam-person`](../../crates/adam-person/README.md) | The check of who a message was sent for (`identity/v1`): the signed person assertion, the cached keys it is checked against, and the gate that reads it. | `adam-a2a-runtime`, `adam-service` |

## Schedules and export

| Crate | What it is | Used by |
|---|---|---|
| [`adam-schedule`](../../crates/adam-schedule/README.md) | A folder's schedules, which are parked runs ([ADR 0060](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0060-schedules-are-parked-runs.md)): when they are due, the ids of their firings, each agent's scheduler `<agent>/adam.schedule`, and `reconcile`. `adam-agent` and the coder run it as a `schedules` worker component with `reconcile_until_stopped`; `adam-engine` calls `reconcile` once at `start`. | `adam-a2a-runtime`, `adam-memory-a2a`, `adam-service`, `adam-coder`, `adam-agent`, `adam-engine` |
| [`adam-export`](../../crates/adam-export/README.md) | Runs as training records ([ADR 0087](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0087-runs-are-exported-as-training-records.md)): one JSON Lines record per run in the chat shape, from one or several `RunSource`s into one `RecordSink`. The binaries' `export` subcommand runs it. See [Export runs for training](../how-to/export-runs-for-training.md). | `adam-service`, optional; `adam-coder`, `adam-agent` |
