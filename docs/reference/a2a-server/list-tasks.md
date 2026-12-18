# ListTasks

The caller's own tasks (never another's, whatever the filters), most recently updated first, by cursor.

| Field | Behaviour |
|---|---|
| `contextId` | only that context |
| `status` | only that state. `completed` is exact in the store. `failed`/`canceled`, `submitted`/`working`, `input-required` and `auth-required` are told apart by reading candidates (at most 500 runs per page: a rare filter gives a short page and a token) |
| `statusTimestampAfter` | last change at or after it |
| `pageSize` | 50 by default, 1 to 100 (larger is clamped; zero or negative means the default) |
| `pageToken` | the `nextPageToken` of **the same caller and filters**; anything else is `InvalidParams` ("invalid page token") |
| `historyLength`, `includeArtifacts` | as in the specification; `artifacts` is omitted unless asked |
| response | `tasks`, `nextPageToken` (empty on the last page), `pageSize`, `totalSize`: **exact without a status filter and for `completed`, an upper bound otherwise** (the in-memory backend counts exactly) |

The token is a cursor (position of the last task), bound to caller and filters by a digest. It is not signed; a forged
position can only move within the forger's own tasks.

Each candidate is built from the record the page returned (`adam_runtime::view_from_record`). A runnable run at version 1
costs one lease read, because a worker claim can still turn it from `submitted` to `working`.
