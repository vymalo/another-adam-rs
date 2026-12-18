# Layout

`#[tool]` turns an `async fn` into a `Tool`: name from the function, description from its doc comment,
argument descriptions from the parameters' doc comments, `State<T>` and `&ToolCtx` parameters resolved from
the call's context, the arguments read and validated with `serde` and described with `schemars`. The
contract, the options and the compile errors are documented in the [`adam` README](../../adam/docs/tool.md#tool)
and in [`docs/reference/agent-files.md`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#the-tool-contract).

## Layout

| File | What |
|---|---|
| `src/lib.rs` | the `proc_macro_attribute` shim: converts token streams and calls `expand` |
| `src/expand.rs` | `expand(attr, item) -> TokenStream`, a pure function over `proc_macro2`: parses the options and the function, checks it, generates the code. A mistake comes back as `compile_error!` tokens (all of them at once). Unit-tested here, which is also what makes it count for coverage: code that runs inside the compiler is not measured, code called from a test is |

Dependencies: `syn` 3, `quote`, `proc-macro2`. The UI tests (`trybuild`) live in the `adam` crate, where
`::adam` resolves.
