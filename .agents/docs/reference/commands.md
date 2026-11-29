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
