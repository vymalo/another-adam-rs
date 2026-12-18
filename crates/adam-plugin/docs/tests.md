# adam-plugin: tests

`tests/conformance.rs` runs `adam_plugin_testkit::plugin_conformance!` (12 cases) against a set with a 20 ms deadline
and one retry:

- an empty set continues; plugins run in order and the first verdict decides;
- `Ask` and `Stop` are verdicts; an `Ask` lets later plugins refuse (H8);
- a rewrite is visible; a panic is `Invalid`; an `Invalid` hook denies;
- a transient failure is retried once, then continues; one that keeps failing denies; a hook past its deadline is
  retryable;
- `after_tool` and `message_received` run their plugins, and a refusal decides.

The panic case was **seen red** with `catch_unwind` removed.

`events_conformance!` runs against the same factory (H5): declarations are valid and agree, every subscription can
match something, and an observer is offered a custom event only when it subscribes. `src/custom.rs` unit-tests the
name rule, patterns, default and dead subscription. **Seen red:** without the reserved-namespace check,
`a_core_namespace_is_refused_on_the_first_segment_without_regard_to_case` and
`a_subscription_to_a_core_event_is_legal_though_a_declaration_there_is_not` fail.
