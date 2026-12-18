# Bodies and heads

`keeps_bodies` / `body_list` / `gc_body` keep a run's **transcript** beside its head (ADR 0055). The contract release writes
the head, the append-only body generation and the tombstone on every commit of a v5 run. **A refused-split
demotion is the exception.** It writes the whole v4 state and no head, so no transcript goes back in a head. `deliver`,
`cancel_run` and `park_again` write the head they read.

A generation is `(run, generation, idx)`. `RunUpdate.body` is `{generation, rows, writer}`: `generation: None` appends rows
after the head's `len`; `Some(new)` is a compaction.

| A duplicate slot | Result |
|---|---|
| the row's `writer` is this attempt | this attempt's retry |
| another attempt's row, same message as this attempt would write | adopted |
| foreign rows older than the orphan grace (5 minutes; a live attempt's insert-to-CAS gap is milliseconds, the default lease 30 s) | collected, insert retried once |
| a live attempt with a different message | `Conflict` |

- A commit with `head: None` leaves the stored head and `head_version` alone. The runtime passes a head for a delivery, a
  cancel and a park, so `None` is only a v4 commit or a refused-split demotion.
- `gc_body` never collects the generation the head names, whatever `keep` says (PostgreSQL schema 14). A store with
  `keeps_bodies() == false` answers `body_list` empty and ignores both fields.

**A hand-built `RunUpdate { .. }` literal stops compiling:** add `head: None, body: None` or use `RunUpdate::new`.
