# Listing tasks

`TaskBackend::list` is one indexed read per page of the run store (`Store::list_runs`, `count_runs`).

- **Scope:** `<subject>:` (an owner's namespace) or exactly `<subject>:<context>` for a `contextId`. A `:` in a subject is escaped, so no namespace is a prefix of another.
- **Order:** last update, newest first, id breaking ties. The `PageToken` of `adam-a2a` carries the position of the last task, never an offset.
- **State is derived, not stored:** `failed` and `canceled` are both a failed run; `submitted` and `working` both a runnable one. A `status` filter narrows by the run statuses its state can come from, then keeps a candidate only if its state matches, reading at most `MAX_SCAN` (500) runs per page. A rare filter gives a short page and a continuing token.
- **Cost:** a candidate is built from the listed record (`adam_runtime::view_from_record`), not re-read. The lease is read only for a runnable run at version 1, the one row whose state can still turn `submitted` to `working`. A 50-task page is one count, one page, and one lease read per such run.
- **`totalSize`** is exact with no status filter and for `completed`; an upper bound for other states.
- Not listed: runs of another agent in the same store, unreadable records, and records whose conversation id has no subject.
