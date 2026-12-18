# `#[tool]` (4)

| In the function | Becomes |
|---|---|
| the doc comment (required) | the tool's description. Wrapped lines are joined with a space; a blank line keeps a paragraph break; list items, headings, quotes and fenced code keep their own lines |
| a doc comment on a parameter | that argument's `description` in the schema |
| `name: T` | a field of the generated arguments struct, which derives `Deserialize` and `JsonSchema`. `T` must be owned; `Option<T>` and `#[serde(default)]` make it optional |
| `#[serde(..)]`, `#[schemars(..)]` on a parameter | copied to that field |
| `&ToolCtx` (at most one, any position) | the call's context: run id, call id, cancellation, progress |
| `State<T>` (any number) | the shared `T` from the agent, read with `ctx.require_state::<T>()?` and reported by `Tool::required_state`, so `try_build` fails at startup when it is missing |
| `#[args] a: MyArgs` | an existing `Deserialize + JsonSchema` struct as the whole argument object; the only model argument |
| the return type | `Result<T, E>` or a bare `T`, with `T: IntoToolOutput` (`ToolOutput`, `String`, `&'static str`, `Value`, `Json<S>`) and `E: Into<ToolError>` |
