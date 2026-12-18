# adam-export: facets and filters

## Facets

A facet is a heuristic, not a fact. It is read from the assistant's tool-call arguments, and `dep` also from tool results. **What a person wrote is never read.** Facets are read before scrubbing and hold names, never values.

| Kind | Derived from |
|---|---|
| `lang` | the extension of each file a tool call names (about forty), and the build tool starting a command (`cargo` is `rust`, `npm` is `javascript`). A URL is not a file |
| `dep` | dependency tables of a `Cargo.toml` or `package.json`, and each `use <crate>::` or `extern crate` in Rust text |

Values are lower case and `_` becomes `-`. `std`, `core`, `alloc`, `crate`, `self`, `super` and `proc_macro` are not dependencies.

Limits: a run that names no file has no `lang`. A `use` of the project's own module counts as a `dep`. A manifest the run never touched is not seen.

## Filter

| Field | Default | Meaning |
|---|---|---|
| `statuses` | `[Done]` | only these; empty for all |
| `since`, `until` | none | `updated_at` at or after / before |
| `require` | none | facets every record needs, e.g. `("lang", "rust")` |
| `include_compacted` | `false` | keep compacted runs |
| `min_turns` | `1` | fewest model calls |
| `verified_only` | `false` | only runs with at least one pull request, all `verified` |

A record also needs at least one assistant message. With `Samples::Turn` a compacted run is kept whatever `include_compacted` says, because its samples start at the last compaction.

`Filter::parse_requirement("lang=rust")` trims both sides and lower-cases the value.
