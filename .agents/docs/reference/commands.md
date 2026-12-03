# Commands and checks

For people: [Testing](../../../docs/how-to/testing.md) and [Contribute](../../../docs/how-to/contribute.md). This page holds the
commands that CI runs and the rules for commits and pull requests. The entry point for agents is
[`CLAUDE.md`](../../../CLAUDE.md).

## Commands

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --features adam-llm-agent/schema,adam-assembly/dev,adam/dev,adam-assembly/mcp,adam/mcp -- -D warnings
cargo test --workspace --doc --locked
cargo nextest run --workspace --locked --features adam-llm-agent/schema,adam-assembly/dev,adam/dev,adam-assembly/mcp,adam/mcp   # CI adds --profile ci
cargo test -p adam --test ui              # `#[tool]` compile tests; the rustc-worded half needs ADAM_TRYBUILD=1 on the CI toolchain
docker compose up -d --wait               # the databases and mocks the tests use (docs/how-to/testing.md)
npm --prefix tools/docs-check ci          # once per clone
node tools/docs-check/check-docs.mjs
git config core.hooksPath .githooks       # once per clone: the local hooks (Conventional Commits; cargo fmt --check on a commit that stages Rust)
```

Tests that need a database skip when their variable is unset and fail under `ADAM_TEST_REQUIRE_DB=1`; CI sets it. MSRV is `rust-version` in `Cargo.toml` (CI job `msrv`). Database suites need `ADAM_TEST_POSTGRES_URL` and
`ADAM_TEST_MONGODB_URI`. The CI jobs are the reference: `.github/workflows/ci.yml` and `coder.yml`.

## Commits and pull requests

Use Conventional Commits (`feat(scope): ...`, `fix`, `docs`, `test`). The coder workflow writes
`chore(deploy): bump coder to sha-<7>`.

`tools/commit-lint.sh` enforces the format. It runs in the local hook (`git config core.hooksPath .githooks`, once per
clone). It runs in CI too (`commit-lint.yml`, on the commits and the pull request's title). release-please reads the subjects to choose
the next version (ADR 0084). There is no pull request template (*verified 2026-11-27*).

Work on a branch and open a pull request against `main`. Never edit `deploy/coder/values.yaml` `image.tag` by hand: the
coder workflow bumps it.

## The stronger tests (ADR 0095, T5)

* `sh tools/stronger-tests.sh [--quick|--full] [--only memory|sqlite|postgres|mongodb|budgets|faults]`: one `cargo nextest run --profile stronger --locked -p <crates>
  --features <crate>/stronger -E 'binary(~stronger_)'`. It sets `ADAM_TEST_REQUIRE_DB=1`, one `ADAM_TEST_SEED` for every adapter (printed with the counts
  and the replay line before the run), and the counts of the mode (quick: 256 sequences of 20 operations, 20 race rounds; full: 4096, 80, 200).
  `CARGO_TOOLCHAIN=+x.y.z` selects a toolchain. Profile `stronger` in `.config/nextest.toml`: `retries = 0`, `fail-fast = false`, the sweep group.
* `--only faults` (ADR 0095, T3b) is the wire faults and the kills: `-E 'binary(=stronger_proxy_faults) | binary(=stronger_kills)'` on the PostgreSQL and MongoDB crates, with
  `ADAM_TEST_REQUIRE_TOXIPROXY=1`. Every other selection adds `& !(...)` so the default run never touches a proxy or kills a container. It needs
  `ADAM_TEST_TOXIPROXY_URL`, `ADAM_TEST_POSTGRES_CONTAINER`, `ADAM_TEST_MONGODB_CONTAINER` and, when toxiproxy does not see the databases at the address the tests use,
  `ADAM_TEST_POSTGRES_UPSTREAM` / `ADAM_TEST_MONGODB_UPSTREAM`; the nextest groups `store-faults-postgres` and `store-faults-mongodb` run one test of a database at a time.
* `.github/workflows/stronger.yml`: triggers `push` to `main` and `fix/tests/**` (`paths-ignore` docs and `*.md`) and `workflow_dispatch`
  (input `issue`). Jobs: `seed` (one seed for the run), `stronger` (matrix: all adapters on MongoDB 8.0; the MongoDB adapter on 5.0; PostgreSQL 18.7 by digest as
  `ci.yml`), `budgets`, `faults` (its own PostgreSQL, MongoDB 8.0 and toxiproxy 2.13.0 by `docker run`, host network for toxiproxy, 40 minutes), `issue`. Group `stronger-<ref>`: `fix/tests/**` cancels the superseded run, `main` does not (GitHub still replaces a *pending* run, ADR 0084).
* The `issue` job runs on `main` (and on a dispatch with `issue: true`, a dry run on any ref) when `stronger` is `success` or `failure`, never `cancelled`; a `fix/tests/**`
  push never opens or closes an issue. Title `the stronger tests are red on <ref>`, found by its exact title; a red run opens it or comments on it with the run, the seed
  and a compare link from the last green run of the workflow on that ref; a green run closes it. No group of its own: the workflow's `stronger-<ref>` group runs one run of a ref at a time, so two reports never interleave; `issues: write` on that job only.
* Check the invariants of [the 0095 page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md): no `retries`,
  `#[ignore]` or skip, and the feature keeps the targets out of the default build.
