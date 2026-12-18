# Configuration: limits and repeats

Part of [configuration](configuration.md).

| Field | Meaning |
|---|---|
| `repeats` | runs of every cell, 1 to 10 (default 1). A repeat is a paid run: the pilot's projection and the per-run reservations count every one. Repeats of one task are not independent, so a cell's interval is indicative |
| `limits` | the same for both agents: `minutes` (the time limit of a run, 50), `steps` (adam's turn limit and OpenCode's `steps`, 200), `cancelGraceSeconds` (60), `outputTokens` (the meter's clamp of every call's output, and OpenCode's output limit, 8192). A reasoning arm needs more: at 8192 reasoning used it all and no answer came (2026-11-21) |
| `timeouts` | the meter's first-byte and idle timeouts in seconds |
| `tasks` | task sources and grading ([tasks](tasks-sources.md)) |
