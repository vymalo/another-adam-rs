# Roadmap: missing, runtime and stores

Part of the [roadmap](../../ROADMAP.md). None has a card yet unless named.

| What | Why it matters |
|---|---|
| The store service, so an agent's pod holds no database credential (ADR 0053, slices 4 to 7) | no credential in an agent's pod |
| Replicated SQLite and a run resumed on a new machine (ADR 0078, proposed) | a lost device keeps its runs |
| A folder agent that sleeps on a named queue (ADR 0074, proposed) | long waits without a held run |
| Metrics and traces for the runtime (ADR 0075, proposed; OTLP is composed, two span kinds built, no metrics listener) | an operator sees what the runtime does (ANR-268) |
| A coder's snapshot plugin (ADR 0050, H11; `ExecHook` (H10) and the hook volume (P3) are built) | a run that can be reverted |
| Which L1 problems the promotion pass reads: every caller's, not only the agent's own | a deployed pass finds a candidate |
| The dev TUI, host adapters (axum/tower), sandboxes as adapters | not planned |
| Editing workers and sub-agent worktrees | on hold |
