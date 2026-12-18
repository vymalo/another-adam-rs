# A run parked on the model

A run whose model call was refused under a provider that parks (ADR 0067) keeps its conversation and waits to call again (see `adam-llm-agent`). Its task reads `state.model_wait` (`src/model_park.rs`):

| The park | Task |
|---|---|
| refusal of status 401 or 403, timer or not | `auth-required`, the reason as status message |
| until woken | `input-required`, the reason as message (also `default_prompt`'s last fallback; a host's `PromptFn` does not hide it) |
| on a timer | `working`, the reason as status message |
| [busy model](../../../docs/reference/model-busy.md) | `working` |

**A child parked on the model** (ADR 0067 decision 5): the root's task copies the child's wait (`/pending_wait/model_wait`). It is `input-required` with the child's reason when the child waits until woken, `working` when on a timer. A child's 401 or 403 is never `auth-required` on the root: the gateway refused the child's call, not the root's.

Continued in [Messages to a parked run](model-park-messages.md).
