# Concurrency

Every call runs on a blocking thread (`tokio::task::spawn_blocking`) and takes the one connection
behind an awaited `tokio::sync::Mutex` (ADR 0101; locked on the runtime and moved owned into the blocking task), so the async runtime never waits on the file; one process has one writer, and
nothing needs serializing beyond that lock. A call that is one statement (a headless commit, a
create, a claim, a lease call, a journal append) runs on its own, atomic by itself; a commit that
writes body rows or blob references, and a purge, is one `BEGIN IMMEDIATE` transaction around two
or three statements, the blob references **after** the compare-and-set, so a commit refused as missing, stale or busy answers its own error and rolls back whole (the reference needs the run's row, and a commit to a run that is not there is `NotFound`, not a foreign-key error). SQLite has no `FOR UPDATE SKIP LOCKED`; one writer process does not need it.
