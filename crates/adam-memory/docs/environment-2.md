# Environment (2)

* `a_restart_on_the_same_folder_reads_what_was_written`, and `a_fresh_folder_reads_nothing`;
* `the_folder_holds_plain_json_files`;
* `a_second_open_of_one_folder_is_refused_until_the_first_is_dropped` (`MemoryError::Locked`, then the open succeeds once the first memory is dropped);
* `two_scopes_share_a_folder_and_a_restart_keeps_them_apart`;
* `a_corrupt_file_is_reported_not_served`.

`cargo test -p adam-memory --test lesson` runs
[`memory_conformance!`](../../adam-memory-testkit/README.md) against `InProcessMemory`, over one shared
store so two configured scopes are two scopes on one store. The same suite runs against the
PostgreSQL adapter in [`adam-store-postgres`](../../adam-store-postgres/README.md) (`tests/memory.rs`,
feature `memory`).

`cargo test -p adam-memory --test evidence` runs
[`evidence_conformance!`](../../adam-memory-testkit/README.md) against `InProcessEvidence`, over one shared
store, likewise.

`cargo test -p adam-memory --test promotion --test promotion_wrapped` runs
[`promotion_conformance!`](../../adam-memory-testkit/README.md) against the reference rule, once directly and once
through an explicit `Rule` (how a host's wrapper is held to the cases). No database or adapter is involved.
