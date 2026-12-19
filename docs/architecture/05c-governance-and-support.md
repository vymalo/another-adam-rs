# Governance and support blocks

The crates that limit what a run may use, configure and observe a process, and extend the loop. The concepts are in [cross-cutting concepts](08-crosscutting-concepts.md).

## Resource governance

| Crate | What it is |
|---|---|
| `adam-budget` | `Budget`, `Pool`, the `Admission` port and the `Permit`. Pure, no I/O. |
| `adam-admission-local` | `LocalAdmission`: one process, a semaphore per pool and conversation, one token bucket. |
| `adam-device-state` | The `DeviceState` port (four readings a host pushes) and `FakeDevice`. |
| `adam-confine` | Backends of `Confine`: `Rlimits`, `SystemdScope` (Unix) and `JobLimits` (Windows). |

What holds: [admission and confine](08a-resource-governance.md).

## Configuration, telemetry, extension

| Crate | What it is |
|---|---|
| `adam-config` | The loader: optional YAML or JSON file, environment over it, secret references. Each binary gives it a key table. |
| `adam-otel` | OTLP/HTTP spans, metrics and logs; off unless an endpoint is set; closed label set. |
| `adam-plugin` | Hook vocabulary: `Plugin`, `Decision`, `HookSet`, custom events. Needs neither loop nor runtime. |
| `adam-hook-exec` | The `adam-hooks/1` adapter: a program on stdio behind `Plugin`, so an operator adds a policy without a build ([protocol](../reference/hooks-protocol.md)). |

What holds: [configuration, secrets and telemetry](08b-configuration-secrets-and-telemetry.md), [plugins and hooks](crosscutting/04-plugins-and-hooks.md).

More: [memory, sessions, questions, schedules and export](building-blocks/04-memory-schedules-and-export.md).
