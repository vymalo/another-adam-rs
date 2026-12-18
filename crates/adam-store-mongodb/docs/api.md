# MongoDB store: API

- `MongoStore::connect(uri, db)`; `new(database)` reuses your `Database` handle.
- `with_collection_prefix(prefix)`: default `adam_`; alphanumerics, `_`, `-`; at most 40 characters.
- `database()`, `SCHEMA_VERSION` (6).
- `gc_body(run, keep, before)` deletes body generations written before `before`. The commit path gives a one-hour
  grace. The generation the head names is never collected.
- `blob_stored(id)` is one `find_one`, so a split does not re-send bytes an earlier commit uploaded.
- `create_run` and `commit_run` return the record with `state` `null`.
- `load_run`, `load_head`, the claim, `open_run_for_conversation` and the listings return the **contract
  document**: the head when `head_version == version`, else the stored `state` (ADR 0055).
- `run_header` is one `find_one` projected to the header and `lease_until`, never the state.
- `codec::{json_to_bson, bson_to_json, encode_key, decode_key}` escape `$ref`, dotted, empty and NUL keys. Other keys
  are stored verbatim, so `state.messages.0.role` stays a valid query path.

Sections that left the README on 2026-12-03 (schema 5, owner field, errors, properties) are in
[the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-store-mongodb/README.md).
