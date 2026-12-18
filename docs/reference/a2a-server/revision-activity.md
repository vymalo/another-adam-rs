# The revision activity endpoint

`GET /internal/activity/revision` (`revision-activity/v1`) is served where `/internal/activity` is, behind the same
bearer. It answers `{"extension", "replayEpoch", "minReplayEpoch", "openRuns"}` and holds counts and epochs only.

- `openRuns` counts the store's open runs (a parked one included, a finished one not) that started on an epoch this build
  replays. A run of another epoch belongs to another revision.
- It is **omitted**, never `0`, when no agent is registered or the store gives no per-epoch counts. Every built-in store
  does; an adapter that cannot says unknown. A reader keeps the revision on anything but the number `0`.
- A store error is `503`. The aliases of earlier drafts are `404`.
