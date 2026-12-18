# Forgetting

`LessonLimits::default()` gives L2 128 lessons an audience, 1 KiB a text field, 200 characters a
root cause, and 16 anchors and 16 sources an entry. The lesson and field bounds are the ADR's; the
anchor and source counts are not — the ADR bounds every list but names no count, so this slice's
value is 16 each. The bound counts the lessons an audience **serves**; a retired lesson is kept and
does not count, so retiring frees a slot, and a write that would make the audience serve more than
the limit is refused. There is no time-based sweep at L2: a lesson's evidence turns and it is
retired, not deleted.

## Forgetting
