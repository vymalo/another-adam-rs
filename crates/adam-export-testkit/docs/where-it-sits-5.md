# Where it sits (5)

| Sink case | What it pins down |
|---|---|
| `an_empty_sink_finishes_with_nothing` | `finish` on nothing leaves the destination empty |
| `records_arrive_in_order_once_finished` | five records, in order, once, after `finish` |
| `finish_twice_is_harmless` | a second `finish` succeeds and adds nothing |
| `a_put_after_finish_is_refused` | `Internal`, and nothing is written |
| `a_record_reads_back_whole` | every optional field (`source`, `parent`, `sample`, reasoning, an outcome's `pull_requests` and `checks`, line breaks in text) reads back equal |

```rust
async fn make_source(seeds: Vec<adam_export_testkit::SeedRun>) -> Option<Box<dyn adam_export::RunSource>> {
    /* a fresh store or dump holding `seeds`; None when its variable is unset */
}
adam_export_testkit::source_conformance!(make_source);

async fn make_sink() -> Option<adam_export_testkit::SinkFixture> {
    /* a fresh bucket prefix, table or file, and a Readback that lists it */
}
adam_export_testkit::sink_conformance!(make_sink);
```
