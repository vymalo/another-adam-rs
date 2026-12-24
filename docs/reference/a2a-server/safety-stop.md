# A run a safety check stopped

Part of [the A2A server](../a2a-server.md).

A run that a safety check of the agent stops ends as a `canceled` task. The metadata of its status message says which check it was:

| Key | Value | When |
|---|---|---|
| `adam.stop` | `cpu_guard` | the [CPU guard](../../how-to/turn-on-the-cpu-guard.md) stopped the run, with `action: stop` |

The value is a code of a closed list. Decide on the code, never on the text of the message. A client that meets a code it does not know treats the task as any other `canceled` task.

The key is absent for every other cancel: a client's `CancelTask`, a time limit, a parent run that ended. It carries no threshold, command, path or person.

A subagent works in the pod of its root run, so the root's task carries the code. A run that ended before the guard acted keeps its state and gets no code. Only the guard's [log line](../../how-to/turn-on-the-cpu-guard/what-it-logs.md) tells of it.

Names: `STOP_METADATA_KEY` and `STOP_CPU_GUARD` of `crates/adam-a2a`.
