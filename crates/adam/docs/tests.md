# Tests

* `crates/adam-macros/src/expand.rs`: unit tests of the expansion on token streams (every option, every
  parameter kind, every error message, the doc-comment joining).
* `tests/tool_macro.rs`: generated tools through a real `LlmAgent` and `MockModel` on the in-memory
  store: arguments in, output back, bad input, state, `try_build`, cancellation context, `classify`.
* `tests/ui.rs`: `trybuild`. `tests/ui/pass/*.rs` must compile, `tests/ui/fail/*.rs` must fail with the
  message in the `.stderr` beside it (errors the macro produces, stable across toolchains). The errors
  rustc itself produces (`tests/ui/rustc/*.rs`) change wording between toolchains, so they run only with
  `ADAM_TRYBUILD=1`, in the CI job pinned to one toolchain. To regenerate snapshots:
  `TRYBUILD=overwrite cargo test -p adam --test ui` (and with `ADAM_TRYBUILD=1` for the rustc ones).
* `tests/ui/pass/urgency_exhaustive.rs` and `tests/ui/rustc/urgency_missing_arm.rs` are not about `#[tool]`: they hold the
  urgency enums of `adam-model` closed (ADR 0098, rule 3): a `match` naming every variant compiles, one that misses a
  variant is E0004.
* The example above is a doctest.

### More
