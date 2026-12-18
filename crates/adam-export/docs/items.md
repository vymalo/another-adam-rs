# adam-export: items

Conversion (all pure):

- `record_of(&RunMeta, &Conversation, &ExportOptions) -> Record`: one run, one record.
- `record_with(.., Option<&RequestShape>, ..)`: the same with the prompt and tools the run recorded, which win over the current ones.
- `samples_of(.., &[TurnRequest], ..) -> Vec<Record>`: one record per assistant turn since the last compaction.
- `estimated_tokens(&Record)`: characters / 4, rounded up.
- `pull_requests_of`, `checks_of`: what a run delivered, from its `pull_request` and `checks` artifacts.

Pipeline:

- `Exporter::new(Filter, ExportOptions).run(&[&dyn RunSource], &mut dyn RecordSink) -> Summary`. It reads each source's runs by page, writes the accepted records, then finishes the sink.
- `export_runs(..)`: one `RuntimeSource` into `JsonLines`; the writer must be `Send`.
- `RuntimeSource::new(Runtime)`, `.only(agents)`, `.named(label)`; `JsonLines::new(W)`.

Options:

- `ExportOptions::new(Pseudonyms)`, then `.scrub(..)`, `.include_reasoning(bool)`, `.current(agent, shape)`, `.samples(Samples::Run | Turn)`, `.max_tokens(Option<u32>)` (a record over it is left out whole).
- `Scrub` (a closure works); `Pseudonyms` (HMAC-SHA256, `new(key)`).
- `Summary`: counts of runs seen, written, filtered, unreadable, over budget, and samples lost to compaction.
- `ExportError`: `Source`, `Sink`, `Labels` (several sources, one unlabeled). Implements `Classify`.
- Image and file parts become `[image]` and `[file]`: no id, name or bytes.

Literals of `RunMeta`, `Summary`, `Record` and `Outcome` outside the crate need `..Default::default()`.
