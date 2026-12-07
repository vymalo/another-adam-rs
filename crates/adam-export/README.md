# adam-export

Turns adam-rs runs into training records: one JSON Lines record per run, in the chat shape most
trainers read, with the facets a stack filter needs, the outcome the store holds, every string
scrubbed and every id a pseudonym. The conversion is pure: no store driver and no I/O. Where runs
come from and where records go are two ports, `RunSource` and `RecordSink`, with an adapter each
here (`RuntimeSource` over any `Store`, `JsonLines` over any `std::io::Write`) and their
conformance suites in [`adam-export-testkit`](../adam-export-testkit/README.md). The `Exporter`
reads one or several sources into one sink.

The decision is
[ADR 0087](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0087-runs-are-exported-as-training-records.md),
slices E1, E4 (the outcome contract) and E5 (per-turn samples). The binaries' `export` subcommand (slice E2) is described in
[`adam-agent`](../../bin/adam-agent/README.md) and [`adam-coder`](../../crates/adam-coder/README.md);
the training pipeline around it is the guide
[Export runs for training](../../docs/how-to/export-runs-for-training.md).

## What is in it

| Item | Purpose |
|---|---|
| `record_of(&RunMeta, &Conversation, &ExportOptions) -> Record` | One run to one record. Pure. |
| `record_with(&RunMeta, &Conversation, Option<&RequestShape>, &ExportOptions) -> Record` | The same, with the prompt and tools the run recorded (`Conversation::request`, read from the store); they win over the current ones and the record says `recorded`. |
| `samples_of(&RunMeta, &Conversation, &[TurnRequest], &ExportOptions) -> Vec<Record>` | One record per assistant turn since the run's last compaction, oldest first: the request of that call and its answer last (*Per-turn samples*). Pure; applies no token budget. |
| `TurnRequest { turn, shape: RequestShape }` | The prompt and tools a run recorded for its calls from `turn` on (`Conversation::requests`, read from the store). |
| `Samples` | `Run` (the default: one record per run) or `Turn` (one per assistant turn). |
| `estimated_tokens(&Record) -> u64` | The characters of a record's messages and tools divided by four, rounded up: an estimate, adam's own rule (`adam-llm-agent`'s history estimate). |
| `turns_lost_to_compaction(&Conversation) -> u32` | The run's turns before its last compaction, which have no sample. |
| `RunMeta`, `RunMeta::of(&RunRecord, error)`, `.with_artifacts(..)` | A run's bookkeeping without its state: id, agent, conversation id, parent, status, times, error, and its JSON artifacts (`artifacts: Vec<RunArtifact>`, what the outcome is read from; `of` leaves it empty). The field is new: **breaking** for a `RunMeta { .. }` literal outside the crate. |
| `RunArtifact::new(name, mime_type, data)`, `RunArtifact::json(name, data)` | One JSON artifact of a run, as it committed it. `#[non_exhaustive]`. |
| `pull_requests_of(&[RunArtifact], &Pseudonyms) -> Vec<PullRequestOutcome>`, `checks_of(&[RunArtifact]) -> Option<ChecksOutcome>` | What a run delivered, read from the artifacts of the outcome contract (*The outcome contract*). Pure. |
| `PULL_REQUEST_ARTIFACT`, `CHECKS_ARTIFACT`, `JSON_MEDIA_TYPE` | The contract's names: `pull_request`, `checks`, `application/json`. |
| `ExportOptions` | `new(Pseudonyms)`, then `.scrub(..)` (the deployment's secrets), `.include_reasoning(bool)`, `.current(agent, RequestShape)` (the agent's current prompt and tools), `.samples(Samples)` and `.max_tokens(Option<u32>)` (the driver leaves out a record over it, whole). |
| `RequestShape` | A system prompt and a list of `ToolSpec`, as the export passes them. |
| `Exporter::new(Filter, ExportOptions)`, `.run(&[&dyn RunSource], &mut dyn RecordSink) -> Result<Summary, ExportError>` | The pipeline: for each source, for each of its agents, reads the runs page by page and puts the records the filter accepts into the sink: one per run, or its samples with `Samples::Turn`, each under `max_tokens`; then finishes the sink. *Ports and adapters*, below. |
| `RunSource` (port), `SourceQuery`, `SourcePage`, `SourceRun`, `Skipped`, `Cursor`, `SourceError` | Where runs come from. |
| `RuntimeSource::new(Runtime)`, `.only(agents)`, `.named(label)` | The source over a runtime, so over every `Store` adapter. |
| `RecordSink` (port), `SinkError` | Where records go. |
| `JsonLines::new(W: Write + Send)`, `.into_inner()`, `.get_ref()` | The sink of one JSON object per line, flushed on `finish`. |
| `export_runs(&Runtime, agents, &Filter, &ExportOptions, &mut (impl Write + Send)) -> Result<Summary, ExportError>` | The convenience path: an `Exporter` over one unnamed `RuntimeSource` into `JsonLines` (`export_runs_is_the_exporter_over_one_unnamed_runtime_source`). The writer must now be `Send`. |
| `write_record(&mut impl Write, &Record)` | One record as one line of JSON, as `JsonLines` writes it. |
| `Summary` | `seen`, `written` (records: runs, or samples), `filtered` (runs), `not_a_conversation`, `unreadable`, `over_budget` (records left out by `max_tokens`), `turns_lost_to_compaction` and `inexact` (samples written with `exact: false`), summed over every source. **Breaking** for a `Summary { .. }` literal outside the crate: it needs the three new fields or `..Summary::default()`. |
| `ExportError` | `Source` (a page failed; its class), `Sink` (its class: a write is `Transient`, a put after `finish` `Internal`), `Labels` (several sources and one has no label of its own: `Invalid`, nothing read). `#[non_exhaustive]`. Implements `Classify`. **Breaking**: it was `Runtime`, `Write`, `Json`. |
| `Filter` | Which records are written; `Filter::parse_requirement("lang=rust")`. See *Filters*. |
| `Record`, `ChatMessage`, `ChatToolCall`, `FunctionCall`, `ToolDef`, `FunctionDef`, `Outcome`, `OutcomeArtifact`, `PullRequestOutcome`, `ChecksOutcome`, `Facets`, `ToolsSource`, `TrainOn`, `Sample`, `SCHEMA` | The record (below). `Serialize` and `Deserialize`. `Record` gained `train_on`, `sample` and `source`, `Outcome` gained `pull_requests` and `checks` (and `Outcome::verified`): **breaking** for a `Record { .. }` or `Outcome { .. }` literal outside the crate. |
| `facets` (module) | `facets_of(&[Message]) -> Facets`, the kinds `LANG` and `DEP`. |
| `Scrub`, `NoSecrets`, `scrub_known_shapes` | What removes secrets. A closure `Fn(&str) -> String` is a `Scrub`. |
| `Pseudonyms`, `NoRandomness` | HMAC-SHA256 pseudonyms; `Pseudonyms::new(key)` or `Pseudonyms::random()`. |
| `IMAGE_PLACEHOLDER` | `[image]`, what an image part becomes. |
| `FILE_PLACEHOLDER` | `[file]`, what a file part (named by id) becomes: never its id, its name or its bytes. |

## Facets

A facet is a heuristic, not a fact. Both kinds are read from the assistant's tool call arguments;
`dep` also from tool results. **What a person wrote is never read for facets.**

| Kind | Derived from |
|---|---|
| `lang` | the extension of each file a tool call names (`src/main.rs` is `rust`; about forty extensions, `.toml`, `.md`, `.yaml` and `.json` included), and the build tool that starts a command or follows `&&` or `\|` (`cargo` and `rustc` are `rust`, `npm` is `javascript`, ...). A URL is not a file |
| `dep` | the dependency tables of a `Cargo.toml` (`[dependencies]`, `[dev-dependencies]`, `[build-dependencies]`, their `[workspace.*]` and `[target.*.*]` forms, and `[dependencies.<name>]`), the `dependencies`, `devDependencies`, `peerDependencies` and `optionalDependencies` of a `package.json`, and the crate of each `use <crate>::` or `extern crate` in Rust text. A file reader's line-number prefix is ignored |

Values are lower case, and a crate's `_` is written `-`, so `use tower_http::` and
`tower-http = "0.6"` are one dependency. `std`, `core`, `alloc`, `crate`, `self`, `super` and
`proc_macro` are not dependencies. Limits: a run that never names a file has no `lang`; a `use` of
one of the project's own modules counts as a `dep`; a manifest the run never read or wrote is not
seen. Facets are read before the text is scrubbed, and are names, never values.

## Filters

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

## Environment

None: the crate reads no variable. The binaries read `EXPORT_PSEUDONYM_KEY` for the key of
`Pseudonyms::new` ([environment variables](../../docs/reference/environment.md)).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md):

- [The record: `adam.export/v1`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md#the-record-adamexportv1)
- [Per-turn samples](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md#per-turn-samples)
- [Privacy](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md#privacy)
- [The outcome contract](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md#the-outcome-contract)
- [Ports and adapters](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md#ports-and-adapters)
- [`RuntimeSource` and its limits](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md#runtimesource-and-its-limits)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md#tests)
- [See also](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-export/README.md#see-also)
