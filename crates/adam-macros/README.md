# adam-macros

The `#[tool]` attribute macro of adam-rs. **Use it through [`adam`](../adam/README.md)** (`adam::prelude::*`). The generated code needs `::adam::__private` (or the crate named by `#[tool(crate = ..)]`).

`#[tool]` turns an `async fn` into a `Tool`:

- name from the function, description from its doc comment, argument descriptions from the parameters' doc comments;
- `State<T>` and `&ToolCtx` parameters come from the call's context;
- arguments are read and validated with `serde` and described with `schemars`.

The contract, options and compile errors: the [`adam` README](../adam/docs/tool-macro.md) and [agent files](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-tool-contract).

## Layout

- `src/lib.rs`: the `proc_macro_attribute` shim. It converts token streams and calls `expand`.
- `src/expand.rs`: `expand(attr, item) -> TokenStream`, a pure function over `proc_macro2`. It parses, checks and generates code. Mistakes come back as `compile_error!` tokens, all at once. It is unit-tested here because code that runs inside the compiler is not measured for coverage.

Dependencies: `syn` 3, `quote`, `proc-macro2`. The `trybuild` UI tests live in `adam`, where `::adam` resolves.

## Tests

`cargo test -p adam-macros` runs the unit tests of `expand.rs`: `step`, `label` and `icon`, and every refusal of `retry(...)`.

The word lists `STEP_KINDS`, `STEP_ICONS` and `RETRY_CLASSES` are repeated in `adam-runtime`. `crates/adam/tests/tool_macro.rs` checks they match.
