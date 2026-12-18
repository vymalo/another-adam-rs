# The in-process variant (2)

`LossyNotifier::new(inner)` wraps any `Notifier`; `set(Fault)` changes what it does to every signal published through it,
for every clone: `Fault::None`, `DropAll`, `Drop { per_mille, seed }` (the same seed drops the same signals),
`Duplicate(n)` and `Delay(duration)` (published later, in a task of its own). `published()`, `dropped()`, `duplicated()` and
`delayed()` count what it did, so a test can prove the fault bit. Subscribers are untouched: the signals that pass arrive as
they do from the inner notifier. It is the tool for Rule 5, a notification is never the truth (ADR 0095,
slice T3): `tests/lossy.rs` runs two runtimes over the in-memory store through it and checks that runs still complete,
once and right, with every signal dropped, half of them dropped, each one duplicated five times and each one late, and that a
cancel is found by the watch; one case shows that with a 30 s poll and every signal dropped the run does *not* move.
