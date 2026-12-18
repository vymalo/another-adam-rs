# Tests

The suite has no tests of its own: it is the tests. `cargo test -p adam-admission-local` runs it
against the in-process admission, and the crate's `tests/conformance.rs` adds the cases of its own.
