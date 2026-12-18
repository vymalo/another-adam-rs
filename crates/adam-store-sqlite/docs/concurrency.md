# SQLite store: concurrency

Every call runs on a blocking thread (`spawn_blocking`) and takes the one connection behind an awaited
`tokio::sync::Mutex` (ADR 0101), so the async runtime never waits on the file. One process has one writer.

- A one-statement call (headless commit, create, claim, lease call, journal append) is atomic by itself.
- A commit that writes body rows or blob references, and a purge, is one `BEGIN IMMEDIATE` transaction of two or three
  statements. The blob references go **after** the compare-and-set, so a refused commit rolls back whole and answers
  its own error. A commit to a missing run is `NotFound`, not a foreign-key error.

SQLite has no `FOR UPDATE SKIP LOCKED`. One writer process does not need it.
