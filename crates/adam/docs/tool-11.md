# `#[tool]` (11)

| Mistake | Message |
|---|---|
| no doc comment | `#[tool]` needs a doc comment: it is the description the model reads |
| not `async` | `#[tool]` functions must be `async` |
| generic, `where`, or `impl Trait` | `#[tool]` functions cannot be generic; model arguments are deserialized into concrete types |
| `self` receiver | `#[tool]` works on free functions; put shared state in `State<T>` |
| `&str` argument | model arguments must be owned (`String`, not `&str`): they are deserialized from JSON |
| two `&ToolCtx` | at most one `&ToolCtx` parameter |
| `#[args]` with another model argument | `#[args]` must be the only model argument |
| a bad tool name | tool names must match `^[a-z][a-z0-9_]{0,63}$` |
| an unknown option | unknown `#[tool]` option `aproval`; expected one of: name, type, strict, classify, asks_user, paged, crate, step, label, icon, parallel, path, access, retry |
| on a struct or trait | `#[tool]` goes on an `async fn` |

Every mistake of one function is reported in one compile. rustc reports the rest, with messages
written for it: an argument type without `Deserialize` or `JsonSchema` ("`Foo` cannot be a `#[tool]`
argument"), and a return type that is not a tool result.
