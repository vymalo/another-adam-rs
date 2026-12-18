# Optional a2a features, signing, traces and notifications (3)

| Variable | Meaning | Default |
|---|---|---|
| `A2A_SCHEDULES` | lists the `schedules/v1` extension and lets a caller create, list and delete schedules of their own; each firing is a task of that caller's ([the extension](../extensions.md)) | `false` |
| `A2A_SCHEDULES_MAX_PER_CALLER` | the most open schedules one caller may have (1 to 1000) | `20` |
| `A2A_SCHEDULES_MIN_INTERVAL_SECS` | the shortest gap between two firings of a caller's `cron`, and the shortest `after` (1 to 86400) | `60` |
| `A2A_SCHEDULES_MAX_PROMPT_BYTES` | the most bytes of a caller's schedule prompt (1 to 1048576) | `16384` |

### Who the person is (`identity/v1`, roles that serve A2A)

Off by default. With the mode on, each message carries a short-lived signed assertion of who the person is. The agent checks it against the orchestrator's published keys before anything is written. The facts, not the assertion, reach the run. A bad value is a startup problem (exit 78) that names the variable. [The extension and what the agent does with it](../extensions/identity.md).
