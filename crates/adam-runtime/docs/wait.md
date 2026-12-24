# Waiting up to a limit

`Transition::Wait { state, until }` waits for a message, but no later than `until`.

| | `Park`, no timer | `Park`, with a timer | `Wait` |
|---|---|---|---|
| A message steps the agent | yes | yes | yes |
| Time steps the agent | never | at `wake_at` | at `until` |
| `RunView::waiting` | `true` | `false` | `true` |
| Counts toward the run's time limit | no | yes | no |

Use it when a person must answer and the run can go on without them. The agent finds an empty inbox when the limit
stepped it.

The limit is stored in the run (`wait_until`), so a restart keeps it. A worker of an older build does not know it: it
keeps the run waiting and drops the limit. Update every worker before an agent uses `Wait`.

Back to [adam-runtime](../README.md).
