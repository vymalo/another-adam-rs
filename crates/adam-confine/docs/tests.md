# Tests

`tests/conformance.rs` runs `confine_conformance!` over both backends, and the card's proof: the same 700 MB memory
hog finishes under `NoConfine` and does not under a 256 MB limit. The `scope` cases skip where no user manager makes a
scope; `ADAM_TEST_REQUIRE_SYSTEMD=1` (CI sets it) turns that into a failure and `ci_has_the_full_scope` requires all
three controllers. The process flood runs only against a backend that enforces everything.

```sh
cargo test -p adam-confine
# a machine where the limits are the point: inside a scope of its own
systemd-run --user --scope -p MemoryMax=4G -p TasksMax=4096 cargo test -p adam-confine -- --test-threads 1
```

## The command sandbox (ADR 0116)
