# Roadmap: from the family's roadmap

Items the [roadmap](../../ROADMAP.md) took from the family's (read 2026-11-28).

| What | State then | Card |
|---|---|---|
| Versions, so code can change while runs are in flight | Missing (2026-11-20). A deploy that changes steps fails runs with `NonDeterminism` (ADR 0004, decision 4). Envelope versioned, steps not | [sys#402](https://github.com/vymalo/another-agentic-system/issues/402) |
| Checkouts kept between jobs | Must of R3 (2026-11-19): a second job continues a dirty tree | [sys#341](https://github.com/vymalo/another-agentic-system/issues/341) slices 1 to 4 |
| A run pod's size class in `usage/v1` | Built (2026-12-23): the card's `usage/v1` entry declares the sandbox and its CPU and memory limits (#1063). The orchestrator refuses a run over its limit before dispatch (sys#1264) | [sys#282](https://github.com/vymalo/another-agentic-system/issues/282) (closed) |
| Embedded slices left (ADR 0047) | Musts of R2 (2026-11-19): person's directory, local agent (7), macOS self-hosted runner (8), local sandbox (9) | [sys#387](https://github.com/vymalo/another-agentic-system/issues/387) |
| The bench against OpenCode, with intervals | R2's first exit criterion, a baseline not a gate. Pilot (5 tasks, 40 runs, 2026-11-21): adam ahead on quality, ~4x OpenCode's cost per run | [sys#345](https://github.com/vymalo/another-agentic-system/issues/345) slice 8 |
| `workspace` as default dev container with no `devcontainer.json` | ADR 0052 slice 7b, decided 2026-12-12 (by digest, opt-in per repository). Built, chart too (7c, #955); names (`RUN_POD_WORKSPACE_IMAGE`, `.adam/environment.json`) are draft | none yet |
