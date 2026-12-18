# Contributing: set up, build and test

Part of [contributing](../contribute.md).

You need Rust (the MSRV is `rust-version` in `Cargo.toml`), `cargo-nextest`, Docker with Compose v2, and Node for the
docs checker.

```sh
docker compose up -d --wait               # the databases and mocks the tests use
export ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@127.0.0.1:5432/adam_test
export ADAM_TEST_MONGODB_URI=mongodb://127.0.0.1:27017
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --features adam-llm-agent/schema,adam-assembly/dev,adam/dev,adam-assembly/mcp,adam/mcp,adam-engine/mcp -- -D warnings
cargo test --workspace --doc --locked
cargo nextest run --workspace --locked --features adam-llm-agent/schema,adam-assembly/dev,adam/dev,adam-assembly/mcp,adam/mcp,adam-engine/mcp   # CI adds --profile ci
cargo test -p adam --test ui              # #[tool] compile tests; the rustc-worded half needs ADAM_TRYBUILD=1 on the CI toolchain
npm --prefix tools/docs-check ci          # once per clone
node tools/docs-check/check-docs.mjs      # diagrams, links, anchors, crate READMEs, first-party skills
```

A database suite is skipped when its variable is unset; CI sets `ADAM_TEST_REQUIRE_DB=1` so it cannot pass by
skipping. No credential? [Run it locally](../run-locally.md). Every suite: [testing](../testing.md).
CI: [`.github/workflows`](../../../.github/workflows).
