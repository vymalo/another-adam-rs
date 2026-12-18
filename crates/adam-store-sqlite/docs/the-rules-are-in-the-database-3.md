# The rules are in the database (3)

| one open run per conversation, a configuration or an entry of no run | the partial unique index, the foreign keys |

A trigger refuses with `RAISE(ABORT, 'adam:<code>')`; the crate maps the code to a `StoreError`
(`NonDeterminism`, `Conflict` for a body slot) and any other to `InvalidInput`. A list of ids
(agents, busy runs, statuses, blob digests, body rows) is one JSON parameter read with `json_each`,
so a statement's text never changes with its arguments and **every statement is prepared once**
(`prepare_cached`, a cache of 512). What stays Rust, because SQLite has no procedures: the body
write's plan (which generation, from which row, the head's patch; `adam_core::store::head_body`),
the lease clearing at `migrate` (it rests on the file lock), the refusal of a newer schema, the NUL
rule and the clock; and the second statement of a refused write that must say who won (the lost
commit, the other name at a journal position, the id of a duplicate create).
