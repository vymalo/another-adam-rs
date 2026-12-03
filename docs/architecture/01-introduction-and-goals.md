# Introduction and goals

adam-rs is a Rust workspace of 48 crates for **durable AI agents**. An agent is a state machine: the
runtime saves its state after every step, so a worker that dies loses nothing and another resumes from
the last saved step. Every piece of infrastructure (database, model, code host, A2A backend) sits
behind a trait, chosen at build time.

## The mental model

| Word | Meaning |
|---|---|
| **Run** | One execution of an agent. Its id is the A2A `task_id`. The runtime keeps its state in `RunRecord::state` (JSON) and commits every transition with a compare-and-swap on `version`. |
| **Step** | One side effect, `ctx.step(name, ..)`. Its outcome is written to the **journal**, keyed `(run, seq)`. On replay the recorded outcome is returned and the effect does not run again. The first writer wins; a different step name at the same `seq` fails the run with `NonDeterminism`. |
| **Lease** | A worker's claim on a due run for a TTL. It avoids wasted work. **Correctness is the `version` compare-and-swap**: a worker whose lease expired cannot overwrite newer state. |
| **Conversation** | At most one open (runnable or parked) run per `(agent, conversation_id)`, enforced by a unique index. A second message resumes the open run instead of starting another. |
| **Port** | A trait that a crate defines and others implement (`Store`, `ModelClient`, `TaskBackend`, `CodeHost`, `Environment`, `Notifier`). Swapping is a build-time choice, never a runtime plugin. |
| **Signal** | A hint over `LISTEN`/`NOTIFY` that makes a worker or a step react at once. Never the truth: polling and the store decide. |

What survives a crash is the run record and the journal. What does not is anything in memory: live
events, streamed text, a lease.
