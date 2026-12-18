# Schema and versions

A body row another attempt wrote is adopted when its message is the one this attempt would write,
taken over when it is older than the five-minute orphan grace, and a live different row is a
`Conflict`. `gc_body` and `purge_finished` collect the rest; `gc_body` never collects the generation the run's head names, whatever `keep` it is given.

## Schema and versions

The tables are the PostgreSQL ones with SQLite types: `<prefix>runs` (`state` and `head` are JSON
text, timestamps are whole milliseconds since the epoch), `<prefix>journal` (with `signature TEXT`,
the runtime's `adam-step/v1` signature of the entry, nullable, schema version 2), `<prefix>push`,
`<prefix>blob`, `<prefix>run_blob`, `<prefix>body` and `<prefix>meta`. One open run per
conversation is a partial unique index. A listing is a keyset page on `(updated_at, id)`.
