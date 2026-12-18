# The promotion suite

```rust
fn available() -> bool {
    adam_core::testing::test_env("ADAM_TEST_MY_DB_URL").is_some()
}

adam_memory_testkit::memory_conformance!(crate::make, crate::available);
```

The suites assume the store holds nothing under their fixed scopes and audiences. A persistent
adapter must clear those keys before the run, or prefix every scope the macro hands it with a
per-run value.

## The promotion suite

The promotion rule (`adam_memory::{evidence, candidates}`) is pure, so `promotion_conformance!` takes **no adapter**.
It exists so another implementation of the rule, or a host's wrapper of it, is held to the same cases: the
cases run against a `Rule`, the two functions as plain function pointers.

```rust
// The reference rule, `adam_memory::{evidence, candidates}`.
adam_memory_testkit::promotion_conformance!();

// Your own: any `fn`s with `adam_memory`'s signatures.
adam_memory_testkit::promotion_conformance!(adam_memory_testkit::Rule::new(my_evidence, my_candidates));
```
