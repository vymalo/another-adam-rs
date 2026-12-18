# The supervisor (2)

```mermaid
sequenceDiagram
  participant H as Host app
  participant S as Host::run
  participant C as control-plane components
  participant W as worker components
  H->>S: run(shutdown)
  S->>C: start (if the role runs them)
  S->>W: start (if the role runs them)
  H-->>S: shutdown resolves, or a component ends on its own
  Note over S: health.shutting_down() is true
  S->>C: cancel
  C-->>S: end within the drain time, or abort
  S->>W: cancel
  W-->>S: end within the grace time, or abort
  S-->>H: Ok, or the first failure
```

```mermaid
stateDiagram-v2
  [*] --> Running: components started
  Running --> DrainingControlPlane: shutdown, or a component ended
  DrainingControlPlane --> StoppingWorkers: control plane ended, or drain time over (abort)
  StoppingWorkers --> Stopped: workers ended, or grace time over (abort)
  Stopped --> [*]
```
