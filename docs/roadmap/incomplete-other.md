# Roadmap: incomplete, other

Part of the [roadmap](../../ROADMAP.md).

| What | State | What would prove it |
|---|---|---|
| The SQL adapters keep their rules in the database (ADR 0082; ANR-1148) | every slice built (PostgreSQL schema 14, SQLite 4; 2026-12-10) | the store suite after each slice |
| Images in | built, off by default; the provider's wire shape is unverified | a real provider's answer |
| Parity gaps between surfaces | the table moved to the maintainers' repository (#746, 2026-12-03), so it is not read here. Re-read 2026-12-18 against the code: gap 1 (#274) is closed (`bin/adam-agent/src/serve.rs`), and gap 11 is half closed (`otel.*` have chart values; `MODEL_OAUTH_*` are set through `config.extraEnv` with `config.modelAuth` and rendered into `adam.yaml`, with no key of their own in `values.yaml`; `MODEL_CA_FILE` can only be set through `config.extraEnv` too, with no CA mount: the chart says it is not modelled yet; the chart refuses `RUN_CERT_*`). Open: 10 (end to end through the orchestrator, ANR-1016), 26 (`adam-confine` has no macOS backend; its Windows backend, `JobLimits`, is built and awaits its first `windows-test` run), 27 (no resource report on an A2A surface). Gap 33 (`Say` has no mode) is closed: `Say::with_mode`, checked against the folder's modes | the maintainers' table with gaps 1 and 11 updated, and no open gap |
| `uploads/v1` end to end (gap 10, the adam half) | adam proves its client with `features/uploads/upload.feature` in `adam-scenarios` (2026-12-19): the real `share_text`, upload client and `PUT` against a fake thread-tools endpoint and a fake bucket. The coder's `share_file` has its own tests (`share_upload.rs`). Not proven: the run against the real orchestrator and a presigning store (sys#1197, not merged) | that run passes in the orchestrator's stack |
| Known gaps in the docs | none left in [child runs](../reference/child-runs/overlap-and-cancel.md) (2026-12-14). Re-read 2026-12-18: every `crates/`, `bin/`, `deploy/` and `dev/` path the docs and roadmap name exists, except one wrong test path in the extensions page, now fixed. Prose claims were not all re-proven | a claim-by-claim re-read of every page |
