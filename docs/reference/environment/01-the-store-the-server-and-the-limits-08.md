# The store, the server and the limits (8)

| Variable | Meaning | Default |
|---|---|---|
| `SESSION_MAX_WORKING` | the most rounds of one conversation working at once, 1 to 32 and at most `SESSION_MAX_OPEN` (when it is not set, the default is cut down to `SESSION_MAX_OPEN`, so a small `SESSION_MAX_OPEN` alone is fine; set both and conflicting is exit 78); a start, or a message that would start a round, past it is refused (by a control plane for a person's start, by a worker for the model's); `limits.max_working_sessions` may lower it; the same on every role | `4` |
| `SESSION_MAX_ROUNDS` | the most rounds one session may have, a close included, 2 to 200; `limits.max_session_rounds` may lower it | `20` |
| `SESSION_IDLE_DAYS` | days a kept-open session may sit idle (its latest round ended, nobody wrote to it) before it **reads closed**: it takes no message and frees its place under `SESSION_MAX_OPEN`; a round that works never expires. 1 to 365. Set it the same on every process that serves one database, and purge finished runs only after longer than this | `7` |
| `RUN_RETENTION_DAYS` | days a **finished** (done or failed) run is kept, with its journal, before a worker deletes it. 1 to 36500, or `off` to keep everything. **Destructive default:** unset deletes finished runs older than 90 days; a run that is open is never touched. Read by every role, swept by `all` and `worker` | `90` |
