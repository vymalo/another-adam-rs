# adam-export-testkit

The conformance suites of the two ports of [`adam-export`](../adam-export/README.md): `RunSource` (where runs come from) and `RecordSink` (where records go). Like [`adam-store-testkit`](../adam-store-testkit/README.md), it is its own crate to avoid a dev-dependency cycle. ADR 0087.

An adapter lists it as a dev-dependency:

```rust
async fn make_source(seeds: Vec<adam_export_testkit::SeedRun>) -> Option<Box<dyn adam_export::RunSource>> {
    /* a fresh store holding `seeds`; None when its variable is unset */
}
adam_export_testkit::source_conformance!(make_source);

async fn make_sink() -> Option<adam_export_testkit::SinkFixture> {
    /* a fresh destination and a Readback that lists it */
}
adam_export_testkit::sink_conformance!(make_sink);
```

The caller needs `tokio` (`macros`, `rt-multi-thread`) as a dev-dependency. `None` skips the suite, or fails it under `ADAM_TEST_REQUIRE_DB=1`. Cases name their agents uniquely, so they may share a database.

## API

- `source_conformance!` (7 cases), `sink_conformance!` (5 cases): [what they pin down](docs/cases.md).
- `SeedRun::new(agent, status, state)`, `::done(agent, text)`, `.with_artifact(..)`. **A maker must store the artifacts**, or `a_run_keeps_its_json_artifacts_in_order` fails.
- `SeedState`: `Conversation`, `Other` (not a conversation), `Unreadable`.
- `SinkFixture { sink, readback }`; `SharedBuffer`, a `Write` that is also a `Readback`.

No Cargo features. Reference runs: `tests/runtime_source.rs` (`RuntimeSource` over `MemoryStore`) and `tests/json_lines.rs` (`JsonLines`).
