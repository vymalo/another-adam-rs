# Files: stack, agents and runner

Part of the [bench guide](../README.md). Paths are under `bench/lib/` unless noted.

| File | What |
|---|---|
| `stack.mjs`, `bench/compose.yaml`, `relay.mjs` | the stack: host containers the harness starts (the coder, the arms, the grading), the relays |
| `a2a.mjs` | the A2A client (bearer in a private field) and `driveTask`: poll, the one nudge, cancel |
| `glibc.mjs` | the glibc runtime OpenCode's binary needs in a musl task image, and the read-only mounts that give it |
| `agents/adam.mjs`, `opencode.mjs`, `common.mjs` | the two drivers (prepare, run, collect, cleanup) and what they share |
| `runner.mjs` | one run through its states, resume of the ledger, a plan one run at a time |
| `plan.mjs`, `schedule.mjs`, `budget.mjs`, `run-cli.mjs` | task blocks in a seeded balanced order; slots and the wait for budget; the pilot's budget and its confirmation; `bench pilot`, `confirm`, `run`, `regrade` |
| `doctor.mjs` | `bench doctor` |
| `agent-script.mjs`, `dryrun.mjs`, `dryrun-checks.mjs`, `cargo xtask bench dry-run` | the scripted model's turns, the dry run and what it asserts |
