# The sandbox on the card

The `usage/v1` card entry says where the agent's commands run, and how big that place may get. A client reads it before it sends work. The `usage/v1` reports are unchanged ([usage members](../../adam-a2a-runtime/docs/usage-and-push.md)).

```json
{"sandbox": {"environment": "kubernetes", "limits": {"memoryBytes": 2147483648}}}
```

| Member of `params.sandbox` | Holds |
|---|---|
| `environment` | `kubernetes` (a pod for each run), `local` (the agent's own container) or `none` (the agent runs no commands) |
| `limits` | with `kubernetes` alone: the run container's **limits**, never its requests |
| `limits.cpuMillis` | millicores, 1 to 2^53-1. Absent: unbounded |
| `limits.memoryBytes` | bytes, 1 to 2^53-1. Absent: unbounded |

The limits come from the run pod template, read at start. A part of a unit is rounded up. A limit of zero bounds nothing, so it is left out, as is a value over 2^53-1. A limit that is not a Kubernetes quantity stops the start.

No `sandbox` member at all means the process cannot tell. A control plane (`ROLE=control-plane`) declares none, because it reads no run environment.

| Process | Declares |
|---|---|
| coder, `RUN_ENVIRONMENT=local` | `local` |
| coder, `RUN_ENVIRONMENT=kubernetes` | `kubernetes` and the limits |
| folder agent with `MCP_ALLOW_STDIO=true` or a hook program | `local` |
| any other folder agent | `none` |

Code: `AgentCardConfig::declare_sandbox` with `SandboxDeclaration`. Decided by the owner on 2026-12-23 (vymalo/another-agentic-system#1077).
