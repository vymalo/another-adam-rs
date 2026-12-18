# Troubleshoot: exit codes of a pod

Part of [troubleshoot by error class](../troubleshoot-by-error-class.md).

| Exit | Meaning | Look at |
|---|---|---|
| 0 | clean shutdown after SIGTERM | nothing |
| 78 | configuration: a bad value, an agent folder that does not load, a `DATABASE_URL` the process cannot serve | the log line, which names the variable ([the store's reasons](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/errors.md#the-stores-exit-78-reasons)) |
| 69 | a dependency was unreachable at boot (Postgres, MongoDB, SQLite) | the database pod and the network policy |
| 71 | the OS refused: a port that cannot bind, a directory that cannot be made | `LISTEN_ADDR` and the volumes |
| 70 | half the process stopped: a panic or internal error | the log line `adam-agent failed` |
| 1 | anything else | the log line |

The values follow BSD `sysexits.h` (*unverified*). A pod that loops on 78 after an upgrade is the commonest case:
[what can need your hand](../upgrade-an-adam-deployment/what-can-need-your-hand.md).
