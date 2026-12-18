# The process (2)

```mermaid
stateDiagram-v2
  [*] --> Connecting
  Connecting --> Listening: migrated, bound
  Connecting --> Failed: no card, a helper of child-sessions/v1 not registered (78), the store down or schema refused, address taken
  Listening --> Draining: the shutdown future resolves
  Listening --> Failed: a component stops on its own
  Draining --> [*]: components stopped, notify flushed
  Failed --> [*]: the others are stopped the same way, the error is returned
```

| Role | Components | Also |
|---|---|---|
| `all` (default) | `a2a-server`, `worker`, `notify` | |
| `control-plane` | `a2a-server`, `notify` | the runtime knows the agent, and the helpers of `child-sessions/v1`, as starters only: no model, no tools |
| `worker` | `worker`, `health`, `notify` | `/healthz` on `LISTEN_ADDR` (and `GET /internal/activity`, bearer-protected, while `ACTIVITY_LISTEN_ADDR` is unset), no A2A |
