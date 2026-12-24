# Layout: docs, crates and deployment

| Path | What |
|---|---|
| `README.md`, `ROADMAP.md`, `docs/` | docs for people: `docs/README.md` (index), then one folder per mode (`tutorials/`, `how-to/`, `reference/`, `explanation/`) plus `architecture/` (arc42, one file per section). The maintainers keep ADRs and reviews privately. `ROADMAP.md` is the library's roadmap (ADR 0100) |
| `.agents/docs/` | docs for agents, not published: [index](../../../.agents/docs/README.md), [writing docs](../../../.agents/docs/how-to/write-these-docs.md), [skills](../../../.agents/docs/how-to/install-the-adam-skills.md), [commands and checks](../../../.agents/docs/reference/commands.md), and the agent page of a `docs/` page at the same relative path |
| `CONTRIBUTING.md`, `SECURITY.md` | how to contribute (claim an issue, build, test, open a pull request) and how to report a vulnerability privately |
| `crates/` (with `adam-coder`, `adam-lsp`), `bin/adam-agent` | libraries, one per concern (`adam-coder` is the coder profile's, `adam-lsp` the language-server client the coder's tools call), and the one agent binary with two profiles; each has a `README.md` |
| `deploy/coder/`, `docker/coder/` | the Helm chart (`cargo xtask chart bump-tag`, `tests/`: renders, goldens, schemas) and the image with smoke tests. **Another repository reads `deploy/coder`:** vymalo/another-agentic-platform renders its parity goldens from this chart at a pinned revision (its `tools/adam-parity/regen.sh`), so what the chart renders for a value is a contract; say so in the pull request when it changes |
