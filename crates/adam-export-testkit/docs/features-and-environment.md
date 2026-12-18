# Features and environment

The calling crate needs `tokio` (features `macros`, `rt-multi-thread`) as a dev-dependency. Each
case names its agents uniquely, so cases may share one database and run in parallel. A source
over a `Store` reached through a `Runtime` needs no suite of its own: `RuntimeSource` passes this
one, and the store passes `store_conformance!`.

## Features and environment

No Cargo features. `ADAM_TEST_REQUIRE_DB=1` turns a skipped suite into a failure.

## Tests

* `tests/runtime_source.rs`: the source suite against `RuntimeSource` over a `MemoryStore` (the
  seeds are written as the runtime's whole-state envelope, their artifacts under its `artifacts`; an unreadable
  one has an unknown version), and `a_cursor_it_did_not_make_is_invalid`.
* `tests/json_lines.rs`: the sink suite against `JsonLines` over a `BufWriter` on a
  `SharedBuffer`, so the cases also check that `finish` flushes.
