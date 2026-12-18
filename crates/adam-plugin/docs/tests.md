# Tests

`tests/conformance.rs` runs `adam_plugin_testkit::plugin_conformance!` (12 cases) against a set with a
20 ms deadline and one retry: an empty set continues, plugins run in order and the first verdict
decides, `Ask` and `Stop` are verdicts, an `Ask` lets the plugins after it refuse (H8), a rewrite is visible, a panic is `Invalid`, an `Invalid` hook
denies, a transient failure is retried once then continues, one that keeps failing denies, a hook past
its deadline is retryable, `after_tool` runs its plugins, and `message_received` runs its plugins and a
refusal decides. The panic case was **seen red** with `catch_unwind` removed (the panic escaped into
the test).
