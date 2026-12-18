# `Plan`

`Plan::default()` injects a scrubber that replaces `SECRET` (`"conformance-secret"`) with
`REDACTION_MARKER` — so a text that holds it is refused — and removes `TOKEN`
(`"conformance-token"`) — so a case can prove a text is scrubbed and then stored. The bounds are
`Limits::default()`, the ADR's. `Plan::new(scrubber)` and `Plan::with_limits(scrubber, limits)`
give a plan of your own; `Plan` is `#[non_exhaustive]`.

`scope(agent)` and `repository_scope(agent)` are the suite's scopes; `draft(root_cause, id)` is a
valid draft with a remedy, a rationale and a prediction.

`LessonPlan::default()` injects the same scrubber with `LessonLimits::default()`. `LessonPlan::new`
and `LessonPlan::with_limits` give one of your own. `audience(name)` is an audience,
`memory_scope(name)` a configured scope, and `lesson_draft(&audience, root_cause)` a valid draft
with a remedy, a rationale and two sources.
