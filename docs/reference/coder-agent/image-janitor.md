# The image janitor

The janitor sweeps scopes on their own, after the workspaces (`crates/adam-coder/src/janitor.rs`). The run that keeps images
in a scope notes itself in it (`owner`, a run id); the sweep asks the store about that run's conversation.

| Scope | Result |
|---|---|
| its conversation **has an open run** | never removed, whatever `SCRATCH_IDLE_DAYS` is (`0` included) |
| its conversation had no task for `SCRATCH_IDLE_DAYS` (7 by default; `0` keeps it only while a run is open) | removed, with or without a workspace |
| no note leads anywhere (no note, a run the store does not know that is not its own, a note that does not lead to the scope) | removed when nothing in it was written for 30 days (`IMAGE_SCOPE_BACKSTOP`) |
| the store cannot answer | stays |
