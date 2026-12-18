# adam-memory-testkit: plans

Each plan is `#[non_exhaustive]`. Its `default()` injects a scrubber that replaces `SECRET` (`"conformance-secret"`) with `REDACTION_MARKER`, so a text holding it is refused. It also removes `TOKEN` (`"conformance-token"`), so a case can prove a text is scrubbed and then stored.

| Plan | Bounds | Helpers |
|---|---|---|
| `Plan` (L1) | `Limits::default()` | `new(scrubber)`, `with_limits(..)`, `scope(agent)`, `repository_scope(agent)`, `draft(root_cause, id)` |
| `LessonPlan` (L2) | `LessonLimits::default()` | `new`, `with_limits`, `audience(name)`, `memory_scope(name)`, `lesson_draft(&audience, root_cause)` (a remedy, a rationale, two sources) |
| `EvidencePlan` | `EvidenceLimits::default()`, except 32 `records_per_scope` so the bound case fills in a few writes | `at(ms)` (an instant after the epoch), `evidence_draft(&audience, l1_scope, root_cause)` |

An evidence draft has five successes from five runs and three conversations, three successful last outcomes, observed between `at(1_000)` and `at(2_000)`, with a remedy.
