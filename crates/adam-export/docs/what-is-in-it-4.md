# What is in it (4)

| `Exporter::new(Filter, ExportOptions)`, `.run(&[&dyn RunSource], &mut dyn RecordSink) -> Result<Summary, ExportError>` | The pipeline: for each source, for each of its agents, reads the runs page by page and puts the records the filter accepts into the sink: one per run, or its samples with `Samples::Turn`, each under `max_tokens`; then finishes the sink. *Ports and adapters*, below. |
| `RunSource` (port), `SourceQuery`, `SourcePage`, `SourceRun`, `Skipped`, `Cursor`, `SourceError` | Where runs come from. |
| `RuntimeSource::new(Runtime)`, `.only(agents)`, `.named(label)` | The source over a runtime, so over every `Store` adapter. |
| `RecordSink` (port), `SinkError` | Where records go. |
| `JsonLines::new(W: Write + Send)`, `.into_inner()`, `.get_ref()` | The sink of one JSON object per line, flushed on `finish`. |
| `export_runs(&Runtime, agents, &Filter, &ExportOptions, &mut (impl Write + Send)) -> Result<Summary, ExportError>` | The convenience path: an `Exporter` over one unnamed `RuntimeSource` into `JsonLines` (`export_runs_is_the_exporter_over_one_unnamed_runtime_source`). The writer must now be `Send`. |
| `write_record(&mut impl Write, &Record)` | One record as one line of JSON, as `JsonLines` writes it. |
