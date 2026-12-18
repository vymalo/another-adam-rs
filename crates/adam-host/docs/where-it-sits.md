# Where it sits

adam-rs is a **library** that any host app embeds. The comparison: eve.dev is a library, NestJS
is the app. The library gives durable runs, stores and protocol adapters. The host is the app
that decides how a process starts, and what it exposes.

A host runs a **control plane** and **workers**, and they are decoupled: one control plane and
N workers, or more, all over one durable store. What runs in a process is a **role**. The role
enum lives here, in adam-rs, so it is the same for every host. A host only says which role its
process runs. It does not define roles of its own.

The crate is small on purpose. By default it needs std, `adam-error` (for `Classify`),
`thiserror`, and the supervisor's tokio. It has no HTTP framework and it never reads the
environment: the host owns the name of the variable (`ROLE`, `ORCH_ROLE`) or the flag.
