# Notify testkit: `LossyNotifier`

`LossyNotifier::new(inner)` wraps any `Notifier`. `set(Fault)` changes what it does to every signal published through
it, for every clone:

- `Fault::None`, `DropAll`, `Drop { per_mille, seed }` (one seed drops the same signals), `Duplicate(n)`, and
  `Delay(duration)` (published later, in a task of its own).
- `published()`, `dropped()`, `duplicated()`, `delayed()` count what it did, so a test can prove the fault bit.
- Subscribers are untouched.

It is the tool for Rule 5, a notification is never the truth (ADR 0095, T3). `tests/lossy.rs` (six cases, always on,
no server) runs two runtimes over the in-memory store through it. Runs still complete, once and right, with every
signal dropped, half dropped, each duplicated five times, and each late. A cancel is found by the watch. One case
shows that with a 30 s poll and every signal dropped, the run does *not* move.
