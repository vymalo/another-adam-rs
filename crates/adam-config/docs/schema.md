# Schema and `print`

| Item | Purpose |
|---|---|
| `schema::generate(table, &Options)`, `schema::render(&Value)` | the JSON Schema (draft 2020-12) and its committed text (keys sorted, two-space indent) |
| `effective(table, &Settings, sources)` | the configuration in force as YAML; secrets are `"<redacted>"`; `sources` adds `# default`, `# file` or `# env` |
| `emit_file(table, &dyn Lookup, schema_url)` | a file for the keys the environment sets; a secret is `${VAR}`, a literal `${` is `$${` |

The schema is built from the table, never by hand: nested objects from dotted keys, a type from `Kind`, the
default, `additionalProperties: false` at every level, and `x-adam-env` (the overriding variable). A number or a
flag may also be a `${...}` string; a secret takes a string matching its reference `pattern`. The meaning sentence comes
from the caller (`Options::describe`, read from `docs/reference/environment.md` by `testkit::reference_page`). A file may carry a top-level
`$schema` string (YAML: a `# yaml-language-server: $schema=...` comment); it sets nothing.

[The testkit](testkit.md) checks each table.
