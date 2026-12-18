# Troubleshoot: the permanent classes

Part of [troubleshoot by error class](../troubleshoot-by-error-class.md).

| Class | Meaning | Client sees | Exit | What to do |
|---|---|---|---|---|
| `Invalid` | the input is wrong for good | `-32602` | 78 | **Fix the input.** At start the log names the variable or file. A resource over its limit is this class, naming the limit |
| `NotFound` | not there, or not visible to this caller | `-32001` | 1 | **Check the id and caller.** Another caller's task reads as absent; a finished run goes after `RUN_RETENTION_DAYS` (90) |
| `Rejected` | valid, but the target's state forbids it: finished, busy, exists, disk full | `-32602`; `-32002` for a cancel | 1 | **Do something else.** A finished task takes no message: start one that continues it. A full disk needs space or a higher limit |
| `Unauthenticated` | a credential is missing or refused: model key, git token, App, registry | `-32603` | 1 | **Check the secret** the log names ([secrets](../deploy-the-coder/secrets.md)). A missing `ExternalSecret` property leaves `CreateContainerConfigError`. |
| `Unsupported` | the peer does not offer this | `-32603` | 1 | None maps here today: a defect, [report it](when-it-is-a-bug.md) |
| `Corrupt` | data breaks an invariant | `-32603` | 70 | **Do not retry; tell someone.** The run fails on purpose. Keep the log, check the store and volume, [report it](when-it-is-a-bug.md) |
| `Internal` | a bug, or an unclassified error | `-32603` | 70 | **Alert and collect** the cause chain, run id and last step: [report it](when-it-is-a-bug.md) |
