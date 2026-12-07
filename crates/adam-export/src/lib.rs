//! Export adam-rs runs as training records ([ADR 0087]): one JSON Lines record per run, in the
//! chat shape most trainers read, with the facets a stack filter needs, the outcome the store
//! holds, every string scrubbed and every id a pseudonym.
//!
//! * [`record_of`] turns a run's bookkeeping ([`RunMeta`]) and its `Conversation` into a
//!   [`Record`]. Pure.
//! * [`samples_of`] turns it into one [`Record`] per assistant turn since the last compaction,
//!   each the request the model was sent at that call and its answer ([`Samples::Turn`]). Pure.
//! * [`Exporter`] is the pipeline: it reads the runs of one or several [`RunSource`]s (the port of
//!   where runs come from) and puts the records a [`Filter`] accepts into a [`RecordSink`] (the
//!   port of where they go). [`RuntimeSource`] is the source over any `Store` through a
//!   [`Runtime`](adam_runtime::Runtime); [`JsonLines`] is the sink over any [`std::io::Write`].
//!   `adam-export-testkit` holds the conformance suites of both ports.
//! * [`export_runs`] is the convenience path: one runtime's agents as JSON Lines to a writer.
//! * [`pull_requests_of`] and [`checks_of`] read what a run delivered from the artifacts of the
//!   outcome contract ([`PULL_REQUEST_ARTIFACT`], [`CHECKS_ARTIFACT`]), which any agent may emit.
//! * [`facets`] derives `lang` and `dep` from a transcript; [`Scrub`] and
//!   [`scrub_known_shapes`] remove secrets; [`Pseudonyms`] hide ids.
//!
//! [ADR 0087]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0087-runs-are-exported-as-training-records.md

mod convert;
mod export;
pub mod facets;
mod filter;
mod outcome;
mod pseudonym;
mod record;
mod runtime_source;
mod sample;
mod scrub;
mod sink;
mod source;

pub use convert::{
    ExportOptions, FILE_PLACEHOLDER, IMAGE_PLACEHOLDER, RequestShape, RunMeta, record_of,
    record_with,
};
pub use export::{ExportError, Exporter, Summary, export_runs, write_record};
pub use filter::Filter;
pub use outcome::{
    CHECKS_ARTIFACT, JSON_MEDIA_TYPE, PULL_REQUEST_ARTIFACT, RunArtifact, checks_of,
    pull_requests_of,
};
pub use pseudonym::{NoRandomness, Pseudonyms};
pub use record::{
    ChatMessage, ChatToolCall, ChecksOutcome, Facets, FunctionCall, FunctionDef, Outcome,
    OutcomeArtifact, PullRequestOutcome, Record, SCHEMA, Sample, ToolDef, ToolsSource, TrainOn,
};
pub use runtime_source::RuntimeSource;
pub use sample::{Samples, TurnRequest, estimated_tokens, samples_of, turns_lost_to_compaction};
pub use scrub::{NoSecrets, Scrub, scrub_known_shapes};
pub use sink::{JsonLines, RecordSink, SinkError};
pub use source::{Cursor, RunSource, Skipped, SourceError, SourcePage, SourceQuery, SourceRun};
