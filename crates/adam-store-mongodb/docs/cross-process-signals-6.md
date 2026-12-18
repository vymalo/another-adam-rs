# Cross-process signals (6)

A commit reads the current document projected to the metadata it needs (`agent`, `conversation_id`,
the version, the parent and the creation time, and only the head's `body` — not its agent or
artifacts): it never reads the state it is about to replace.
`journal_put` first checks that the run exists (one `find`: a run that is gone writes nothing, and an entry found under its id is an orphan, deleted before the answer `NotFound`), then is one upsert whose `$setOnInsert` writes the fields only when the entry is not stored, asked for the document as it was **before**: `null`
means this call wrote the entry, then one check that the run is neither gone nor being purged (and the
entry is taken back out when it is); a document means an earlier writer won, and that one command is the
whole replay. A new entry is three round trips (`find`, `findAndModify`, `find`), a replay two. The check before the write is
what keeps a lost reply (and its retry) from answering for a run that is gone; the check after it is what makes
the write safe without a transaction: a purge tombstones the run before it deletes the
journal. The entry's `signature` is stored as
a string, or `null` for an entry without one (the runtime's `adam-step/v1` signature,
