# Files: money and measure

Part of the [bench guide](../README.md). Paths are under `bench/lib/` unless noted.

| File | What |
|---|---|
| `config.mjs` | schema, validation, the guards, exit 78 |
| `ledger.mjs` | append-only JSON lines, fsynced, one writer (a lock made by linking a file that holds the pid); the fold; the resume rules |
| `cost.mjs` | usage normalised as ADR 0032 does; cost in integer micro-dollars; the worst case |
| `cap.mjs` | reservations, the per-call check, the global stop |
| `meter.mjs` | the only way to the model: the proxy that injects the key, rewrites, clamps and counts ([the meter](the-meter.md)) |
| `scripted-model.mjs` | an OpenAI-compatible server for the tests |
| `stats.mjs` | Wilson intervals, the exact McNemar test, a seeded bootstrap |
| `report.mjs` | the report ([the report](the-report.md)) |
| `urgency.mjs` | urgency and mechanism of a call; the report's table per mechanism |
| `wires.mjs`, `wire-report.mjs` | the three wires, the usage fields read of each, the table per wire |
| `numbers.mjs` | `bench numbers`: the faster-coder epic's three figures, `--against` for two ledgers (ADR 0090 decision 5), what the ledger cannot answer ([NUMBERS.md](../NUMBERS.md)) |
| `classify.mjs` | infrastructure told apart from the agent, from the meter's record |
| `pins.mjs`, `bench/pins.json` | the one place the coder image and OpenCode are pinned |
| `npm.mjs` | OpenCode's binary from npm, checked against its integrity before anything is written |
