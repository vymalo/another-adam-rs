# Cross-process signals (2)

* `MongoStore::connect(uri, db)`: connect and use database `db`.
* `MongoStore::new(database)`: reuse your application's `Database` handle.
* `MongoStore::with_collection_prefix(prefix)`: collection-name prefix
  (default `adam_`; alphanumerics, `_` and `-`, at most 40 characters).
* `MongoStore::database()`, `SCHEMA_VERSION` (6).
* `MongoStore::gc_body(run, keep, before)`: delete the superseded body generations of `run` written before
  `before` (the commit path calls it with a one-hour grace; a test or an operator can pass its own
  cutoff). The generation the run's head names is never collected, whatever `keep` is.
* `Store::blob_stored(id)`: one `find_one` on `_id` in `adam_blob`, so a split that names a file an
  earlier commit uploaded does not send its bytes again.
* `Store::purge_blobs(before)` (and the sweep inside `purge_finished`) reads the blobs that **may be
  orphans**, not every blob (schema version 6). A blob document carries a token `gc` while it is a
  *candidate*: it is set when the blob is stored and whenever a reference to it goes away (a purge, a
  lost commit's cleanup); the sweep clears it for a candidate some run still names, and deletes the
