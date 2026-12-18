# A run as an A2A task

`task_state` (`crates/adam-a2a-runtime/src/convert.rs`) maps a run to a task state.

| Run | A2A task state |
|---|---|
| `Runnable`, version 1, no unexpired lease | `submitted` |
| `Runnable`, version 1, an unexpired lease (`RunView::claimed`) | `working` |
| `Runnable`, or `Parked` with a timer | `working` |
| `Parked` with no timer | `input-required` |
| `Done` | `completed` |
| `Failed`, error starts `cancelled: ` | `canceled` |
| `Failed` otherwise | `failed` |

`Runtime::view` reads the lease **before** the head, so a step that commits between the reads is never shown as `submitted` again. A front that holds only the starter claims nothing: its tasks stay `submitted`.

A task id is derived, not random: `task_id_for(agent, caller, context, messageId)` (`crates/adam-a2a-runtime/src/ids.rs`). A repeated `SendMessage` reaches the task its first attempt made.
