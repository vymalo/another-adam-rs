# The bench: isolation and the meter

Part of [the stack](the-stack.md).

* **Every run has a repository of its own** on the git server (`bench/<slug>-<run hash>.git`), made by the pusher and deleted at cleanup. No run sees another run's `agent/*` branch, whether a second run, the other arm or a retry.
* **The meter is the harness's own** (it holds the ledger's lock and the key). The relay forwards bytes without reading them and closes a connection idle for ten minutes. The meter listens on `BENCH_METER_PORT` (18090) and `BENCH_METER_BIND`, which is **`0.0.0.0`** for the bench: only a path with a 192-bit run token reaches the model. The relays reach it at `BENCH_METER_HOST`, the source address of the host's default route (`ip route get 1.1.1.1`). Under rootless Docker the bridge gateway a container sees is not the host's address.
* **`ALLOW_LOCAL_REPOS` stays on**, because the bench serves plain `http://`; `ALLOWED_REPO_HOSTS` is the git server only. The coder's policy then accepts a local path or `file://` URL (`Policy::check`, `crates/adam-workspace`). Its container holds only the work directory, so that reaches nothing of the host's.
