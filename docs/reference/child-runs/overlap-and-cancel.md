# Overlap and cancel

- **Starts of one turn overlap.** `subagent_start` with `wait: false` (and no `session.wait: true` in the subagent's file)
  declares that it reads the workspace (`files`, `commands`) and nothing else. So two in one turn run together. They count
  against `SESSION_MAX_WORKING` and `SESSION_MAX_OPEN` one at a time. A start that waits, and every other session tool,
  runs alone, in the model's order.
- **A cancel reaches a remote task a tool of your own started.** When a run parked on `AwaitRemote` is cancelled, the agent calls `Tool::cancel_remote(task)` of the tool that returned it. The call is made once, best effort, on its own task, with no retry and a 10-second limit. The default does nothing, so a tool that starts remote tasks implements it. A remote **session** is stopped by
  its own run, which sends `CancelTask`.
