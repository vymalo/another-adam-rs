# Roadmap: from the family's roadmap

The items that the [roadmap](../../ROADMAP.md) took from the family's roadmap. It is kept apart to keep that page short.

The family's roadmap, read on 2026-11-28, named these items of this repository that the tables above do not. Each row
keeps the state and the date it had there; none was checked again.

| What | State then | Card |
|---|---|---|
| Versions, so code can change while runs are in flight | Missing (2026-11-20). A deploy that changes which steps run fails those runs with `NonDeterminism` (ADR 0004, decision 4). The state envelope is versioned for a mixed fleet; the steps are not | tracked by [sys#402](https://github.com/vymalo/another-agentic-system/issues/402) |
| A conversation keeps its repository checkouts between jobs | A must of R3, the cloud release (2026-11-19). Done when a second job continues a dirty tree and says so | [sys#341](https://github.com/vymalo/another-agentic-system/issues/341) slices 1 to 4 |
| A run pod's size class in `usage/v1` | A must of R3 (2026-11-19): `usage/v1` reports a run pod's size class with its seconds, so a run at its limit is refused before dispatch | new ticket; [sys#282](https://github.com/vymalo/another-agentic-system/issues/282) |
| The embedded slices left (ADR 0047) | Musts of R2, the desktop release (2026-11-19): the person's directory and a local agent (slice 7), macOS on a self-hosted Mac runner (slice 8), the local sandbox (slice 9) | [sys#387](https://github.com/vymalo/another-agentic-system/issues/387) |
| The bench against OpenCode, with intervals | R2's first exit criterion: a baseline, not a gate. A pilot of 5 tasks, 40 runs and one model put adam's quality ahead; its cost per run was about 4× OpenCode's (2026-11-21) | [sys#345](https://github.com/vymalo/another-agentic-system/issues/345) slice 8 |
| `workspace` as the default dev container for a repository without a `devcontainer.json` | Slice 7b of ADR 0052, decided 2026-12-12 (by digest, opt-in per repository). Built, chart too (7c, #955); names (`RUN_POD_WORKSPACE_IMAGE`, `.adam/environment.json`) are a draft | no card yet |
