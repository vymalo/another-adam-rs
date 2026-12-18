# SQLite store: what stays in Rust

A list of ids (agents, busy runs, statuses, digests, body rows) is one JSON parameter read with `json_each`, so a
statement's text never changes and **every statement is prepared once** (`prepare_cached`, 512).

SQLite has no procedures, so these stay Rust:

- the body write's plan (`adam_core::store::head_body`);
- the lease clearing at `migrate`, which rests on the file lock;
- the refusal of a newer schema, the NUL rule and the clock;
- the second statement of a refused write that must say who won: the lost commit, the other name at a journal
  position, the id of a duplicate create.

A body row another attempt wrote is adopted when its message is the one this attempt would write, and taken over when
older than the five-minute orphan grace. A live different row is a `Conflict`. `gc_body` never collects the generation
the head names.
