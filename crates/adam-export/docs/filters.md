# Filters

| Field | Default | Meaning |
|---|---|---|
| `statuses` | `[Done]` | only these statuses; empty for every one |
| `since`, `until` | none | `updated_at` at or after `since`, before `until` |
| `require` | none | facets every record must have: `("lang", "rust")`, `("dep", "cratestack")` |
| `include_compacted` | `false` | keep runs whose history was compacted |
| `min_turns` | `1` | the fewest model calls |
| `verified_only` | `false` | only runs that delivered verified work, `Outcome::verified`: at least one pull request, and every one `verified` (`--verified-only`) |

A record is also written only when it has at least one assistant message. `Filter::default()` is a
training export's: finished runs, not compacted, with at least one turn. **With `Samples::Turn` a compacted run is kept
whatever `include_compacted` says**: its samples start at its last compaction, so they are what the model was sent;
the filter's other fields decide on the run before its samples are made.
`Filter::parse_requirement` reads `kind=value`, trims both sides and lower-cases the value.
