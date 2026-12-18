# `#[tool]` (8)

| `parallel = "independent" \| "read" \| "write" \| "exclusive"`, `path = "<argument>"`, `access = path::to::fn` | what a call shares with the other calls of its turn (`Tool::access`, ADR 0049). `independent` shares nothing; `read` and `write` use the scope `files`, or `files/<value of the argument named by path>` (normalised lexically: `./` and `.` dropped; an absolute path or one with `..` widens to `files`); `exclusive` is `Alone`; `access` names a `fn(&serde_json::Value) -> ToolAccess` for anything else (`parallel` and `access` are exclusive, `path` goes with `read` or `write` and must name an argument). Two calls conflict when one is `Alone`, or their scopes overlap (equal, or a prefix at a `/`) and one writes. Without any of them the tool is `Alone`: it runs by itself |
| `crate = path` | where `Tool` and `__private` live; default `::adam`. `::adam_llm_agent` works without the facade, see below |

The schema is computed once per tool (a `tokio::sync::OnceCell`, ADR 0101) and is draft 2020-12 with subschemas inlined, no
`$schema` and no `title` (see `spec_for` in `adam-llm-agent`).

### Without the facade

A crate that depends on `adam-llm-agent` alone (feature `schema`) points the macro at it:
