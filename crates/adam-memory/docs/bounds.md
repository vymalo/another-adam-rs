# adam-memory: bounds and forgetting

A write that would break a bound is **refused**, never evicted, so the caller sees it. The ADR names no count for anchors, sources or evidence records: 16, 16 and 4096 are this slice's values.

| Store | Default bounds |
|---|---|
| L1 `Limits` | 64 problems per scope, 16 attempts per problem, 1 KiB a text field, 200 characters a root cause, 16 anchors an attempt |
| L2 `LessonLimits` | 128 lessons an audience, 1 KiB a text field, 200 characters a root cause, 16 anchors and 16 sources an entry |
| `EvidenceLimits` | 4096 records per `MemoryScope`, the lesson text caps, 3 last outcomes |

- **L1 sweep.** It removes attempts recorded before its cutoff, and the problems left empty. Recall serves the freshest problem first.
- **L2 count.** The bound counts the lessons an audience **serves**. A retired lesson is kept and does not count, so retiring frees a slot. L2 has no time sweep: evidence turns and a lesson is retired, not deleted.
- **Evidence.** Replacing a stored record is allowed when the scope is full. No sweep yet: the promotion pass decides when evidence ages out. Errors: `EvidenceFull`, `TooManyOutcomes`, and the byte and character errors.

Deletion: [forgetting](forgetting.md).
