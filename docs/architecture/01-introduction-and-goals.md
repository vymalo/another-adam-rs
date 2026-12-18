# Introduction and goals

adam-rs is a Rust workspace of 48 crates for **durable AI agents**. An agent is a state machine. The runtime saves its state after every step, so a worker that dies loses nothing and another resumes from the last saved step. Every piece of infrastructure (database, model, code host, A2A backend) sits behind a trait, chosen at build time.

## The mental model

| Word | Meaning |
|---|---|
| **Run** | One execution of an agent. Its id is the A2A `task_id`. State is `RunRecord::state` (JSON); every transition commits with a compare-and-swap on `version`. |
| **Step** | One side effect, `ctx.step(name, ..)`. Its outcome goes to the **journal**, keyed `(run, seq)`. A replay returns the recorded outcome and runs no effect. The first writer wins; another step name at the same `seq` fails the run with `NonDeterminism`. |
| **Lease** | A worker's claim on a due run, for a TTL. It avoids wasted work. **The `version` compare-and-swap is the correctness guard**: a worker with an expired lease cannot overwrite newer state. |
| **Conversation** | At most one open run per `(agent, conversation_id)`, by a unique index. A second message resumes it. |
| **Port** | A trait one crate defines and others implement (`Store`, `ModelClient`, `TaskBackend`, `CodeHost`, `Environment`, `Notifier`). A build-time choice, never a runtime plugin. |
| **Signal** | A `LISTEN`/`NOTIFY` hint that wakes a worker. Never the truth: polling and the store decide. |

A crash keeps the run record and the journal. It loses live events, streamed text and the lease.
