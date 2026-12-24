# Layout: local stack, tools, bench, skills and workflows

| Path | What |
|---|---|
| `dev/`, `compose.yaml` | local stack: databases, WireMock mocks, a git server, example agent folders `dev/agents/*/agent`, driven by `cargo xtask dev` |
| `tools/docs-check/` | diagram, link, anchor, crate-README and skill checker (also in CI) |
| `bench/` | the benchmark harness for the coder and OpenCode (ADR 0048): Node ESM, no dependencies, outside the Rust workspace. Its configuration (endpoint, model, prices, key) is the owner's and **never in the repository**. `bench/README.md`; agents pinned in `bench/pins.json`; stack `bench/compose.yaml`; docker dry run `cargo xtask bench dry-run` |
| `.agents/skills/` | first-party (`adam-*`, `update-vendored-skills`) and vendored skills (`skills-lock.json`); `.claude/skills`, `.goose/skills`, `.kiro/skills` are symlinks |
| `.github/workflows/` | `ci.yml` (Rust, docs, compose), `coder.yml` (image, chart, e2e, tag bump), `nightly.yml` (live services), `bench.yml` (`node --test "bench/test/*.test.mjs"`), `bench-dry-run.yml` (`workflow_dispatch` only), `cancel-stale-runs.yml` (cancels a branch's runs when its pull request closes or the branch is deleted; a newer push is each workflow's own `concurrency`) |
