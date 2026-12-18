# The head read

`load_head` is the observer's read (`Runtime::view`). A current head transfers only the head, and a v4 state the run still
carries (a transcript, file bytes) is not read.

- **MongoDB:** one **projected** `find_one` with the head and the record's own fields, never `state`.
- **PostgreSQL:** one `SELECT` of the `served` column, a virtual generated column of the runs table (schema version 8, ADR
  0082): `CASE WHEN jsonb_typeof(head) = 'object' AND (head_version = version OR state = 'null'::jsonb) THEN head ELSE
  state END`. A JSONB `null` is not a head.
- The trait default is `load_run`, which answers the same document.

A stale or absent head serves the state, and only there are its bytes read. That means a run before its first split, or an agent whose `split` returns `None`. It also means a run the expand release converted and a v4 process then committed over. A **cancelled** v4 run is the same.

`head_version != version` is **stale**, not corrupt. The state is served when it is the v4 envelope a v4 commit wrote (the
next step re-splits and rewrites the head). A **tombstoned** run (`state = null`, head behind the version: a pre-S3 process
failed a converted run) serves its head. That comparison is the whole mixed-fleet story in the read direction.
