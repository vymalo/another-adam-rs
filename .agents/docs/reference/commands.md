# Commands and checks

For people: [Testing](../../../docs/how-to/testing.md) and [Contribute](../../../docs/how-to/contribute.md). This page holds the
commands that CI runs and the rules for commits and pull requests. The entry point for agents is
[`CLAUDE.md`](../../../CLAUDE.md).

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --features adam-llm-agent/schema,adam-assembly/dev,adam/dev,adam-assembly/mcp,adam/mcp,adam-engine/mcp,adam-engine/remote -- -D warnings
cargo test --workspace --doc --locked
cargo nextest run --workspace --locked --features adam-llm-agent/schema,adam-assembly/dev,adam/dev,adam-assembly/mcp,adam/mcp,adam-engine/mcp,adam-engine/remote   # CI adds --profile ci
cargo test -p adam --test ui              # `#[tool]` compile tests; the rustc-worded half needs ADAM_TRYBUILD=1 on the CI toolchain
docker compose up -d --wait               # the databases and mocks the tests use (docs/how-to/testing.md)
npm --prefix tools/docs-check ci          # once per clone
node tools/docs-check/check-docs.mjs
git config core.hooksPath .githooks       # once per clone: the local hooks (Conventional Commits; cargo fmt --check on a commit that stages Rust)
```

Tests that need a database skip when their variable is unset and fail under `ADAM_TEST_REQUIRE_DB=1`; CI sets it. MSRV is `rust-version` in `Cargo.toml` (CI job `msrv`). Database suites need `ADAM_TEST_POSTGRES_URL` and
`ADAM_TEST_MONGODB_URI`. The CI jobs are the reference: `.github/workflows/ci.yml` and `coder.yml`.

## The xtask jobs

The repository's checks are Rust, in the crate `tools/xtask`, and run as `cargo xtask <group> <job>` (the alias is in
`.cargo/config.toml`). A job needs `cargo` and nothing else, so it behaves the same on a laptop and on a runner. CI
runs the same command; it never keeps a copy of the logic in a workflow file.

| Command | What it checks |
| --- | --- |
| `cargo xtask check no-shell` | No `.sh` file that `tools/xtask/shell.allow` does not list, and no listed file that is gone. The list only shrinks: never add a line. |
| `cargo xtask check dev-stack` | ADR 0052: the dev stack and CI carry no container engine, and none of the four removed e2e scenarios is named again. It proves each scan on a probe first. `ci.yml` job `fmt`. |
| `cargo xtask check log-messages` | Every `tracing` message is a static string; a value goes in a field, where the logs allowlist decides. It skips `tests/` folders and test modules. `ci.yml` job `fmt`. |
| `cargo xtask check crate-readmes` | Every crate under `crates/` and `bin/` has a `README.md`. `ci.yml` job `fmt`. |
| `cargo xtask check workflow-pins` | Every `uses:` in a workflow or action is at or above the major in `tools/workflow-pins.txt`, and each pin of `mise.toml` equals the version the workflows use. It refuses a shape it cannot read. `ci.yml` job `fmt`. |
| `cargo xtask check versions [vX.Y.Z]` | Every version a release moves is marked `x-release-please-version` and the Cargo lines agree (ADR 0084); with a tag, every marked line is that version. `ci.yml` job `fmt`, and the gate of `release.yml`. Exit 2 for a tag that is not `vX.Y.Z`. |
| `cargo xtask check gate-job` | The `coder.yml` job that `release.yml` waits for exists, by its exact name. `ci.yml` job `fmt`. |
| `cargo xtask check postgres-pin` | Every `image: postgres...` of the workflows and `compose.yaml` is `compose.yaml`'s line, by tag and digest. `ci.yml` job `fmt`. |
| `cargo xtask check trivyignore [FILE]` | Every `.trivyignore` entry has an `exp:` date. One that expires within 30 days prints a `::warning`; an expired or undated one prints `::error` and fails. `TRIVYIGNORE_TODAY` replaces today's date, for tests. `ci.yml` job `release-tools`, and `ci scan-image`. |
| `cargo xtask check compose-project` | Two checkouts get two compose project names (`compose.yaml` pins no `name:`). Needs `docker compose`. `ci.yml` job `compose`. |
| `cargo xtask check vendored-catalogs` | The vendored UI catalogs, the choices vectors and the A2UI v1.0 schemas of `adam-ui` equal the published files at the commits their `UPSTREAM` files name. Needs `curl` and the network. `ci.yml` job `docs`. |
| `cargo xtask check workspace-signature [VALUES [DOCKERFILE]]` | The workspace image the coder pins is signed by the workflow that built it (`cosign verify`), and the Dockerfile's tag is the values file's. Needs `cosign` and the network. `ci.yml` job `workspace-signature`. |
| `cargo xtask ci rustdoc` | Broken or redundant intra-doc links: `cargo doc` with `-D warnings`, with every feature and with the defaults. `ci.yml` job `rustdoc`. |
| `cargo xtask ci dashboards [--check]` | Regenerates every `deploy/dashboards/*.json` from `tools/dashboards/*.py` (they need `python3` only). `--check` also fails on a diff or an untracked dashboard. An orphan `*.json` fails. `ci.yml` job `fmt`. |
| `cargo xtask ci scan-image IMAGE.tar\|REF` | Trivy 0.70.0 (the pinned release binary, sha256 checked) on an image: a fixable HIGH or CRITICAL finding fails. The pin lives in `tools/xtask/src/ci/scan_image.rs`. `coder.yml`, `agent.yml` and `release.yml`. |
| `cargo xtask ci pooler` | The Postgres store behind PgBouncer 1.21 or later in transaction mode (ADR 0092); needs `ADAM_TEST_POSTGRES_URL`. `ci.yml` job `postgres-pooler`. |
| `cargo xtask ci stronger [--quick\|--full\|--deep] [--only ADAPTER]...` | The property and race suites of the store crates (ADR 0095, T5), below. Needs `cargo-nextest`. `stronger.yml`. |
| `cargo xtask ci windows-test` | The tests of the Windows-ported crates (ADR 0114). Run it on Windows; elsewhere the Windows-only tests are not built. A new Windows test goes into `tools/xtask/src/ci/windows_test.rs`. `ci.yml` job `windows-test`. |
| `cargo xtask ci macos-test` | The macOS limits and sandbox of `adam-confine`, with its lint. Run it on a Mac; elsewhere the macOS-only tests are not built. A new macOS test goes into `tools/xtask/src/ci/macos_test.rs`. `ci.yml` job `macos-test`. |
| `cargo xtask check windows-check [self-test]` | Every ported crate (`PORTED` in `tools/xtask/src/check/windows_check.rs`) type-checks with its tests for `x86_64-pc-windows-gnu`. `self-test` plants a Unix-only import in four files and expects each to fail. `ci.yml` job `windows-check`. |
| `cargo xtask check embedded-deps [tree\|self-test]` | The embedded feature set (ADR 0047): each split crate builds with its defaults off and with each feature alone, no dev-dependency turns a gate back on, and adam-engine's tree holds none of the forbidden crates. `self-test` plants `axum`, `rustls` and a turned-on gate. `ci.yml` job `embedded`. |
| `cargo xtask chart`, `image` and `cluster` | The coder's chart, the images and the run pods: [chart, image and cluster jobs](xtask-chart-image-cluster.md). |
| `cargo xtask dev` and `bench` | The end-to-end scenarios, the chat and the probes of the dev stack, and the dry run of the bench: [dev stack jobs](xtask-dev-stack.md). |
| `cargo xtask release sync` | `cargo metadata` on every tracked `Cargo.lock` outside `.agents/`, then `cargo xtask chart render-goldens`. `release-please.yml`. |
| `cargo xtask release registry-digest REF TAG` | The digest of a `ghcr.io` reference. Exit 3: no such tag or package; 2: not a ghcr.io reference. Reads `GHCR_USER` and `GHCR_TOKEN`. `release.yml`. |
| `cargo xtask release homebrew-smoke VERSION SUMS CARGO_TOML` | Homebrew installs adam-agent from the release's formula, which runs. Needs `brew` and `node`. `release.yml` job `adam-agent-smoke`. |

Rules for a job:

1. Write the test first (`cargo test --manifest-path tools/xtask/Cargo.toml`), and see a planted fault fail the job.
2. A child process runs with `util::Cmd`. It does not inherit `RUSTUP_TOOLCHAIN` or the `CARGO_*` variables that
   `cargo run` sets for xtask.
3. A script stays in bash only when it runs where there is no cargo (inside an image, a pod or a container) or is a
   third-party file. `shell.allow` says which, in a heading above each group.
4. Porting a script means: write the job, delete the script, delete its line in `shell.allow`, and change every caller
   (workflow, `justfile`, Dockerfile, doc), all in one commit.

In a CI job that has no Rust toolchain, use the action `.github/actions/xtask`: it installs the stable toolchain and builds xtask.

## The live probe

For people: [Testing](../../../docs/how-to/testing/live-probe.md).

```sh
cargo build -p adam-agent && cargo xtask dev live-probe     # targets from PROBE_* variables; none set = skipped, exit 0
```

* **What drives what.** `cargo xtask dev live-probe` starts `adam-agent` (`ADAM_AGENT_BIN`, else `PATH`, else `target/{release,debug}`)
  once per target and model, on `dev/agents/probe/agent`, with `DATABASE_URL=sqlite://` in a temp dir, `MODEL_WIRE` set to
  `anthropic`, `chat` or `responses`, and `MODEL_INPUT_MODALITIES=text,image` only for the image turn's model. It sends
  `SendStreamingMessage` with `usage/v1` activated; the image is an A2A `raw` part (a 111-byte red PNG).
* **Evidence read from the stream.** The final state `TASK_STATE_COMPLETED`; a non-empty answer; the `usage/v1` reports
  (`call`, `inputTokens`, `outputTokens`) with a tool turn needing at least two; the step line `Write the plan: done` for
  `plan_work` (`crates/adam-ui/src/plan.rs`). If adam renames that step title, the tool check fails: change both.
* **Secrets.** The key reaches the child only in its environment, without the `PROBE_*` variables;
  `adam-agent` is non-dumpable. No key is written to disk. `GITHUB_STEP_SUMMARY` gets a table with no keys.
* **Mocks.** `dev/wiremock/mock-openai/mappings/probe.json` scripts all three wires (streamed only: the agent streams): the
  `plan_work` call (keyed on the probe's prompt text "Call the plan_work tool"), the answer after a tool result, an image
  turn (keyed on an image part in the request) and, for Chat Completions, a text answer. It was run green on 2026-12-03.
* **Workflow.** `.github/workflows/live-probe.yml`: weekly cron and `workflow_dispatch`, job guarded by
  `github.ref == 'refs/heads/main'`, `contents: read`, builds `adam-agent` then runs the job; no target configured is a
  green skip. actionlint 1.7.7 passes with no ignore.
* **Third-party facts.** Model id `claude-haiku-5-5` as the default is *unverified* (taken from the owner's request, 2026-12-03;
  not checked against Anthropic's model list). That llama.cpp's server speaks `POST /v1/chat/completions` with tool calls and
  image parts for a vision model is *unverified*; whether it also serves `/v1/responses` is *unverified*, which is why the
  default wire is `chat` and `responses` is opt-in.

## Commits and pull requests

Use Conventional Commits (`feat(scope): ...`, `fix`, `docs`, `test`). The coder workflow writes
`chore(deploy): bump coder to sha-<7>`.

`tools/commit-lint.sh` enforces the format. It runs in the local hook (`git config core.hooksPath .githooks`, once per
clone). It runs in CI too (`commit-lint.yml`, on the commits and the pull request's title). release-please reads the subjects to choose
the next version (ADR 0084). There is no pull request template (*verified 2026-11-27*).

Work on a branch and open a pull request against `main`. Never edit `deploy/coder/values.yaml` `image.tag` by hand: the
coder workflow bumps it.

## The image scan

* `cargo xtask ci scan-image IMAGE.tar|REF`: Trivy 0.70.0 (the release binary, its sha256 checked) on an image saved with `docker save`, or on a published reference. A fixable HIGH or CRITICAL finding exits 1; the table goes to the job summary. `coder.yml`, `agent.yml` and `release.yml` run it on the image before it is pushed (`coder.yml`, `agent.yml`) or named and signed (`release.yml`). Change the pin in `tools/xtask/src/ci/scan_image.rs` only.

## The stronger tests (ADR 0095, T5)

* `cargo xtask ci stronger [--quick|--full|--deep] [--only memory|sqlite|postgres|mongodb|redis|budgets|faults]`: one `cargo nextest run --profile stronger --locked -p <crates>
  --features <crate>/stronger -E 'binary(~stronger_)'`. It sets `ADAM_TEST_REQUIRE_DB=1`, one `ADAM_TEST_SEED` for every adapter (printed with the counts
  and the replay line before the run), and the counts of the mode (quick: 256 sequences of 20 operations, 20 race rounds; full: 4096, 80, 200; deep: 8192, 120, 600, and it
  raises the fault sweep's and the skew profiles' own caps: `ADAM_TEST_FAULT_SCRIPTS=32`, `ADAM_TEST_FAULT_MAX_OPS=60`, `ADAM_TEST_SKEW_CASES=2048`). `--deep` runs the nextest profile `stronger-deep` (it inherits
  `stronger`; a test is killed after 60 minutes, not 20: three times the work of `--full`, and the MongoDB sweep property takes 8 minutes at the `--full` counts and 33 at the deep counts, issue #784).
  The filter also takes the conformance race cases (`concurrent_commits_single_winner`, `journal_concurrent_writers_agree`, `claim_is_exclusive_under_concurrency`, `pinned_claims_are_exclusive_and_stable_under_concurrency`, `conversation_race_single_winner`, `push_claim_is_exclusive_under_concurrency`, `sixteen_writers_share_one_*`; ADR 0095, T7): they read `ADAM_TEST_RACE_WORKERS` and `ADAM_TEST_RACE_ROUNDS` through `Load::smoke` (unset: their old count, one round), so a mode scales them. Rename one and update `conformance_races` in the script. `CARGO_TOOLCHAIN=+x.y.z` selects a toolchain. Profile `stronger` in `.config/nextest.toml`: `retries = 0`, `fail-fast = false`, the sweep group.
* Memory ports (ADR 0095, T6): feature `stronger` of `adam-memory-testkit` (models, generators, `memory_properties!`, `si_memory_properties!`,
  `evidence_properties!`, `memory_races!`, `si_memory_races!`, `evidence_races!`, `stronger::mutants`), `adam-memory` (the folder),
  `adam-store-postgres` and `adam-store-mongodb` (their `stronger` feature now enables `memory`, target `stronger_memory`) and `adam-memory-redis` (`stronger_memory`).
  `--only memory` runs `adam-store-testkit`, `adam-memory-testkit` and `adam-memory`; `--only redis` needs `ADAM_TEST_REDIS_URL`, a service of the `stronger` job. The
  the cause pool is larger than twice the bound (every adapter keeps every retired lesson). Check: `stronger_mutations` must fail on `AfterTheWrite` and `CheckThenWrite`.
* `--only faults` (ADR 0095, T3b) is the wire faults and the kills: `-E 'binary(=stronger_proxy_faults) | binary(=stronger_kills)'` on the PostgreSQL and MongoDB crates, with
  `ADAM_TEST_REQUIRE_TOXIPROXY=1`. Every other selection adds `& !(...)` so the default run never touches a proxy or kills a container. It needs
  `ADAM_TEST_TOXIPROXY_URL`, `ADAM_TEST_POSTGRES_CONTAINER`, `ADAM_TEST_MONGODB_CONTAINER` and, when toxiproxy does not see the databases at the address the tests use,
  `ADAM_TEST_POSTGRES_UPSTREAM` / `ADAM_TEST_MONGODB_UPSTREAM`; the nextest groups `store-faults-postgres` and `store-faults-mongodb` run one test of a database at a time.
* `.github/workflows/stronger.yml`: triggers `push` to `main` and `fix/tests/**` (`paths-ignore` docs and `*.md`), `workflow_dispatch`
  (input `issue`), and `schedule` (`17 2 * * *`, `main`): the nightly run is `--deep`, its `stronger` legs may take 180 minutes (45 for a push), its group
  is `stronger-deep` (a push never replaces it), and it reports to an issue of its own, `the deep stronger tests are red on main`, whose last-green link
  looks only at earlier nightly runs. Jobs: `seed` (one seed for the run), `stronger` (matrix: all adapters on MongoDB 8.0; the MongoDB adapter on 5.0; PostgreSQL 18.7 by digest as
  `ci.yml`), `budgets`, `faults` (its own PostgreSQL, MongoDB 8.0 and toxiproxy 2.13.0 by `docker run`, host network for toxiproxy; 40 minutes for a push, 120 for the nightly `--deep` run, which also takes `ADAM_TEST_PROXY_SCRIPTS=8`), `issue`. Group `stronger-<ref>`: `fix/tests/**` cancels the superseded run, `main` does not (GitHub still replaces a *pending* run, ADR 0084).
* The `issue` job runs on `main` (and on a dispatch with `issue: true`, a dry run on any ref) when `stronger` is `success` or `failure`, never `cancelled`; a `fix/tests/**`
  push never opens or closes an issue. Title `the stronger tests are red on <ref>`, found by its exact title; a red run opens it or comments on it with the run, the seed
  and a compare link from the last green run of the workflow on that ref; a green run closes it. No group of its own: the workflow's `stronger-<ref>` group runs one run of a ref at a time, so two reports never interleave; `issues: write` on that job only.
* Check the invariants of the 0095 page: no `retries`,
  `#[ignore]` or skip, and the feature keeps the targets out of the default build.
