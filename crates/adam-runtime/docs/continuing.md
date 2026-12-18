# Continuing another run

A new task in a conversation that finished one should remember it. The agent decides what to carry (ADR 0003).

- `Agent::init_continuing(input, prior, prior_run)` and `AgentStarter::init_continuing` return the first state of a
  run continuing `prior_run`. The default returns `init(input)`. **A wrapper that delegates `init` must delegate
  `init_continuing`**, or the continuation stops there.
- `Runtime::start_with_id_continuing(run, agent, input, conversation, prior)` is idempotent (`true` if created). It
  checks whether `run` exists **first**, so a repeat works when the prior is gone.
- `Runtime::start_continuing(agent, input, conversation, prior)` delivers to the conversation's open run if there is
  one, and then does not read `prior`.
- The prior is read with `Store::load_run` and decoded as the registered `State`, so a starter-only front can do it.

**Checked:** `prior` exists (`RuntimeError::NotFound`) and belongs to `agent` (`WrongAgent`, class `Invalid`, never
shown to an A2A client). **Not checked:** that the caller may continue it. The runtime has no owners;
[`adam-a2a-runtime`](../../adam-a2a-runtime/README.md) checks first (`referenceTaskIds`). Status does not matter.

A prior that does not decode is not an error: the run starts as `init` says, with a warning naming the error kind.

`pending_inbox_of(&RunRecord)` reads the messages a run holds that its agent has not consumed. `RunStarter::start_owned_firing`
(from `Ctx::run_starter`) starts a root run in a person's `<subject>:schedule/...` conversation only.
