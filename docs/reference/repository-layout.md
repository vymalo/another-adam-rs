# Repository layout

What each folder of the repository holds. The ideas behind it are in [Concepts](../explanation/concepts.md) and the
crates are mapped in [the architecture](../architecture/05-building-block-view.md#the-crate-map). For agents, how to check a change to any of
these folders: [commands and checks](../../.agents/docs/reference/commands.md).

| Path | What |
|---|---|
| `README.md`, `ROADMAP.md`, `docs/` | the docs for people: `docs/README.md` (index), then one folder per mode: `tutorials/`, `how-to/`, `reference/` and `explanation/`, plus `architecture/` (arc42, one file per section) and `decisions/` (ADR 0048; the other ADRs and the reviews are kept in the maintainers' context repository). `ROADMAP.md` is the library's own roadmap; the product roadmap is `ROADMAP.md` in another-agentic-system, https://github.com/vymalo/another-agentic-system/blob/main/ROADMAP.md ([ADR 0100](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0100-docs-follow-diataxis-plain-language-and-a-context-budget.md)) |
| `.agents/docs/` | the docs for agents, not published: [its index](../../.agents/docs/README.md), [writing docs](../../.agents/docs/how-to/write-these-docs.md) (the split, which page a change updates, the checks), [skills](../../.agents/docs/how-to/install-the-adam-skills.md), [commands and checks](../../.agents/docs/reference/commands.md), and the agent page of a `docs/` page at the same relative path |
| `CONTRIBUTING.md`, `SECURITY.md` | how to contribute (claim an issue, build, test, open a pull request) and how to report a vulnerability privately; the front door for outside contributors |
| `crates/`, `bin/adam-coder`, `bin/adam-agent` | libraries, one per concern, and the two agents (library and binary each); each has a `README.md` |
| `deploy/coder/`, `docker/coder/` | the Helm chart (`bump-tag.sh`, `tests/`: renders, goldens, schemas) and the image with its smoke tests. **`deploy/coder` is read by another repository**: vymalo/another-agentic-platform renders its parity goldens from this chart at a pinned revision (its `tools/adam-parity/regen.sh`), so what the chart renders for a given value is a contract; say so in the pull request when it changes |
| `dev/`, `compose.yaml` | local stack: databases, WireMock mocks, a git server, example agent folders `dev/agents/*/agent`, e2e scripts `dev/*-e2e.sh` |
| `tools/docs-check/` | diagram, link, anchor, crate-README and skill checker (also in CI) |
| `bench/` | the benchmark harness for adam-coder and OpenCode (ADR 0048): Node ESM, no dependencies, outside the Rust workspace; its configuration (endpoint, model, prices, key) is the owner's and **never in the repository**; `bench/README.md`; the agents are pinned in `bench/pins.json`, the stack is `bench/compose.yaml`, `bench/dry-run.sh` is the docker dry run; CI `bench.yml` (`node --test "bench/test/*.test.mjs"`), the dry run `bench-dry-run.yml` (`workflow_dispatch` only) |
| `.agents/skills/` | first-party (`adam-*`, `update-vendored-skills`) and vendored skills (`skills-lock.json`); `.claude/skills`, `.goose/skills`, `.kiro/skills` are symlinks |
| `.github/workflows/` | `ci.yml` (Rust, docs, compose), `coder.yml` (image, chart, e2e, tag bump), `nightly.yml` (live services), `cancel-stale-runs.yml` (cancels a branch's queued and running runs when its pull request closes or the branch is deleted; a newer push is each workflow's own `concurrency`) |
