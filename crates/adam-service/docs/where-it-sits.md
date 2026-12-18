# Where it sits

It is the generic half of what `adam-coder` used to hold itself, moved and not rewritten: the same
components, the same order, the same drain and the same log lines.

## Where it sits

```mermaid
flowchart LR
  bin["crates/adam-coder, bin/adam-agent"] --> svc["adam-service"]
  svc --> a2a["adam-a2a + adam-a2a-runtime"]
  svc --> rt["adam-runtime"]
  svc --> pg["adam-store-postgres + adam-notify-postgres,<br/>adam-store-mongodb, adam-store-sqlite"]
  svc --> host["adam-host (roles, supervisor)"]
  svc --> oa["adam-model-openai (ModelConfig::client)"]
  bin --> asm["adam / adam-assembly (the agent's files)"]
```

The binary reads its files and its own configuration, assembles its agent, and hands this crate
the agent's name, its card and a closure that registers it on the runtime. Nothing here knows what
an agent does.

## Images
