# The process

## The process

```mermaid
sequenceDiagram
  participant B as binary (main)
  participant S as serve
  participant P as Postgres
  participant H as Host (adam-host)
  B->>B: parse the configuration, read the agent's files, assemble the agent
  B->>S: serve(config, Agents { name, card, register, options, inbound, child_sessions }, shutdown)
  S->>S: open the pool without connecting (PgStore::connect_lazy)
  S->>S: PgNotify (LISTEN/NOTIFY) as LiveSignals
  S->>S: Service::new_with(register(Runtime::builder(store)), name, options, live)
  S->>S: every helper of child_sessions is registered, else ServeError::ChildSessions (78), and the card lists the extension
  S->>P: connect, migrate
  S->>S: bind LISTEN_ADDR, log `listening` (addr, role, workers, worker_id)
  S->>H: the components of the role
  H-->>S: shutdown: drain the server, let the steps finish, flush notify
  S-->>B: Ok(()), or the first error
```
