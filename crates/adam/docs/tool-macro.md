# The `#[tool]` macro

An `async fn` with a doc comment becomes a tool. The function stays callable; a struct named
after it (`get_weather` becomes `GetWeather`) implements `Tool`.

| In the function | Becomes |
|---|---|
| doc comment (required) | the description; a parameter's doc is its argument's |
| `name: T` | an owned argument; `Option<T>` or `#[serde(default)]` makes it optional |
| `&ToolCtx` (at most one) | run id, cancellation, progress |
| `State<T>` | shared state; a missing one fails `try_build` |
| `#[args] a: MyArgs` | a whole argument struct, the only model argument |

Bad model input becomes a `ToolOutput::error` the model can correct.

## Options `#[tool(..)]`

| Option | Meaning |
|---|---|
| `name`, `type` | tool name (`^[a-z][a-z0-9_]{0,63}$`), struct name |
| `strict` | refuse unknown argument fields |
| `classify` | the error is `Classify`; retryable classes become `Transient` |
| `retry(attempts, backoff, ..)` | retry policy (ADR 0061); an agent folder's `retry:` wins |
| `paged` | results are pages; the 64 KiB cap asks for a later `offset` |
| `asks_user` | may end with `NeedsInput`, so the call runs alone |
| `step`, `label`, `icon` | how a call is drawn as a step |
| `parallel`, `path`, `access` | what a call shares with its turn (ADR 0049): `independent`, `read`, `write` (scope `files/<path>`) or `exclusive`. Conflict: one is `Alone`, or scopes overlap and one writes. Default: `Alone` |
| `crate = path` | default `::adam`; `::adam_llm_agent` skips the facade |

A broken rule is a compile error that names it, all of a function's in one compile.
