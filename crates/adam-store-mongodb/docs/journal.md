# MongoDB store: journal and commit

A commit reads only the metadata it needs and the head's `body`, never the state it replaces.

`journal_put` returns the stored payload:

1. `find`: the run exists. A gone run writes nothing, and an entry found under its id is an orphan, deleted before
   `NotFound`.
2. One upsert with `$setOnInsert`, asking for the document as it was **before**. `null` means this call wrote the
   entry. A document means an earlier writer won, and that one command is the whole replay.
3. `find`: the run is neither gone nor being purged. If it is, the entry is taken back out.

A new entry is three round trips, a replay two. The first check keeps a lost reply and its retry from answering for a
gone run. The last makes the write safe without a transaction, because a purge tombstones the run before it deletes
the journal.

`signature` is a string, or `null` for an entry without one (the runtime's `adam-step/v1`, ADR 0068). Older documents
read as `None`.

## The write key

`RunUpdate::write_key` (ADR 0094 K1, [`adam-core`](../../adam-core/README.md#the-commits-write-key)) is stored as
`last_write_key`, `null` for none. A commit with an equal key, at `version = expected + 1`, returns the record and
writes nothing. **Breaks code that destructures `RunUpdate`.**
