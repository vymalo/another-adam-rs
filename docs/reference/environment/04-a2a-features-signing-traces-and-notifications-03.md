# Optional a2a features, signing, traces and notifications (3)

| Variable | Meaning | Default |
|---|---|---|
| `A2A_SCHEDULES` | lists the `schedules/v1` extension and lets a caller create, list and delete schedules of their own; each firing is a task of that caller's ([the extension](../extensions.md)) | `false` |
| `A2A_MEMORY` | lists the `memory/v1` extension and lets a verified person see and delete what the agent learned with them ([the extension](../extensions/memory.md)). It needs `PERSON_MODE`, or the process exits 78; a process that can't reach the whole memory logs one error and lists nothing | `false` |
| `A2A_RESOURCES` | lists the `resources/v1` extension and sends the process's pools (`limit`, `inUse`, `waiting`) to the callers of `A2A_RESOURCES_BEARER_TOKENS` while a task works, at its start and then at most every 2 seconds; nothing is listed or sent with no recipient ([the extension](../extensions.md)) | `true` |
| `A2A_RESOURCES_BEARER_TOKENS` | comma-separated tokens that receive the report; each must also be in `A2A_BEARER_TOKENS`, or the process exits 78. A caller not in it may activate the extension and gets no report and no error. Empty or unset: no recipient, which is not an error | unset |
| `A2A_SCHEDULES_MAX_PER_CALLER` | the most open schedules one caller may have (1 to 1000) | `20` |
| `A2A_SCHEDULES_MIN_INTERVAL_SECS` | the shortest gap between two firings of a caller's `cron`, and the shortest `after` (1 to 86400) | `60` |
| `A2A_SCHEDULES_MAX_PROMPT_BYTES` | the most bytes of a caller's schedule prompt (1 to 1048576) | `16384` |

### Who the person is (`identity/v1`, roles that serve A2A)

Off by default. With the mode on, each message carries a short-lived signed assertion of who the person is. The agent checks it against the orchestrator's published keys before anything is written. The facts, not the assertion, reach the run. A bad value is a startup problem (exit 78) that names the variable. [The extension and what the agent does with it](../extensions/identity.md).
