# adam-lsp

The language-server client of the adam-rs coder (ADR 0044, slice 17). It keeps one server per run, slot, language and project root, and maps a model's line and symbol to a server's line and column.

It builds and tests apart from [`adam-coder`](../adam-coder/README.md). **The three tools the model sees stay in the coder** (`file_diagnostics`, `find_definition`, `find_references`, in `adam_coder::tools::lsp`) and call this crate. The coder re-exports the modules.

## Where it sits

Above [`adam-code-tools`](../adam-code-tools/README.md) and [`adam-workspace`](../adam-workspace/README.md), below the coder. From `adam-code-tools` it takes the server's shell, process seats, group kills, confined read and `Redactor`. A *safe* server's slot state is the caller's own type, kept as `dyn Any` (`Gate::remember_reference`).

[The API](docs/api.md) lists the modules. No feature, no variable. The coder's `CoderSettings` give the idle time, server bound and kill wait through a `server::Want`.

## Safety

A server is never trusted.

- What it sends is bounded.
- `workspace/applyEdit` is answered `applied: false`.
- Every server process is killed by group and by the environment's `kill` at each stop point.
- A *safe* server must leave the slot as it found it. The caller compares, and a difference stops the server.
- The crate forbids `unsafe` and takes no `std::sync` lock (ADR 0101).

Tests: `cargo nextest run -p adam-lsp --locked`. Whole-server tests stay in `crates/adam-coder/tests/language_servers.rs`: a binary is only reachable from its own package's tests.
