# A run parked on the model

A run whose model call a parking provider refused (ADR 0067) keeps its conversation and retries
later. Its task state comes from `state.model_wait` (`src/model_park.rs`):

| The park | Task state |
|---|---|
| refusal with status 401 or 403 | `auth-required`, reason as message |
| until woken | `input-required`, reason as message |
| on a timer | `working`, reason as message |
| [busy model](../../../docs/reference/model-busy.md) | `working` |

A run waiting on a parked child copies the child's wait: `input-required` or `working`. A child's 401
or 403 is never `auth-required` on the root, because the gateway refused the child's call.

A message to a parked task is delivered. A message with metadata `adam.resume: true`
(`RESUME_METADATA_KEY`) is a resume: it may have no text and delivers a wake-up the loop drops. For a
parked child the loop sends the child one resume and the words stay at the root. A task not parked
refuses it with `InvalidParams` `NOT_PARKED`, and nothing is written. A resume names its `taskId`.

A run that a shared project's limit stopped says which limit in its status message's metadata: `adam.wait` is
`project_limit_reached`, `project_person_limit_reached`, `project_owner_exhausted` or
`project_pledge_required` (`PROJECT_WAITS` of `adam-a2a`). Its task is `input-required`.
A resume makes the call again with the pair the run has: the gateway asks for the owner's newest pledge itself.

Contract: [A2A server](../../../docs/reference/a2a-server.md).
Tests: `tests/model_park.rs`.
