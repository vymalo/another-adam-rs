# adam-code-tools-testkit

The conformance cases every implementation of [`adam-code-tools`](../adam-code-tools/README.md)'s
`CodeWorkspace` and `CommandWorkspace` must pass, and `DirWorkspace`, the reference implementation over named
directories (ADR 0047, decision 7).

An implementation lists it as a dev-dependency and runs the same cases (the coder's `ToolEnv`, in
`crates/adam-coder/tests/code_workspace.rs`; `DirWorkspace` here). It turns on `adam-code-tools`'s
`test-util`, so it is never a runtime dependency.

| Item | What |
|---|---|
| `code_workspace_conformance!(harness)` | one `#[tokio::test]` per case over a `Harness` (needs `tokio` with `macros`, `rt-multi-thread`) |
| `command_workspace_conformance!(harness)` | the same for `command_cases`, over a `CommandHarness` |
| `DirWorkspace` | `new(secrets)`, `place(name, dir)`, `read_only_place(name, dir)`: places by name, or the only writable one; `git` found from the directory. Commands run in this process (`LocalSession`) within `DEFAULT_LIMITS` (30 s, 16 KiB shown) or `with_limits`; nothing is undone, so its guard is `Unwatched` |
| `detached_ctx()` | a `ToolCtx` of no run |

`Harness` holds a `workspace`, `ctx`, `writable` (the only place a tool may write), an optional `read_only`
(none: its case checks nothing), a `secret` its redactor holds, and `alive`. `CommandHarness`'s secret has no `'`.

Cases: [`CodeWorkspace`](docs/cases.md), [`CommandWorkspace`](docs/command-cases.md). [Tests](docs/tests.md).
Run: `cargo test -p adam-code-tools-testkit` (needs `git`, no database).
