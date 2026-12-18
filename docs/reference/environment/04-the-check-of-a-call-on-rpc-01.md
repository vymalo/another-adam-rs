# Environment variables: the check of a call on `/rpc`

One part of the [environment variables](../environment.md) reference.

### The check of a call on `/rpc`, and who the user is

`POST /rpc/{op_id}` serves the procedures of `crates/adam-a2a/schema/a2a.cstack` (ADR 0108) on the compact signed wire only. The
signature replaces the bearer token, which `/rpc` does not read. The settings are shared by both profiles and read by every role
that serves A2A. With no `VERIFY_REDIS_URL` there is no `/rpc`; a setting of this section without it is exit 78.

| Variable | What it does | Default |
|---|---|---|
| `VERIFY_REDIS_URL` | the identity provider's Redis, `redis://` or `rediss://`: the sealed records of the keys and the deny lists are read from it, and this process's replay claims and counters are written to it. A secret reference in the chart | unset: no `/rpc` |
| `VERIFY_REDIS_CLUSTER` | the URL is a seed node of a Redis cluster | `false` |
| `VERIFY_REDIS_CA_FILE` | the PEM CA of a `rediss://` server under a private CA. It must be an existing file | unset |
| `VERIFY_RECORDS_PREFIX` | where the identity provider writes its records and deny lists; the same prefix the edge reads | `edge:` |
| `VERIFY_REPLAY_PREFIX` | where this process writes its replay claims and rate counters, so its Redis user writes only there. It must not be `VERIFY_RECORDS_PREFIX` | `agent:<name>:` (the agent's name) |
