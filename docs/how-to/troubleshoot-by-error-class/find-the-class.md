# Troubleshoot: find the class

Part of [troubleshoot by error class](../troubleshoot-by-error-class.md).

Every error has a **class**, and the class says what to do before the message does.

| You have | The class is in |
|---|---|
| a pod that exited | the [exit code](exit-codes-of-a-pod.md) |
| a client error | the A2A code, which maps to classes ([the tables](retryable-classes.md)) |
| a run that failed | the run's error text and the step's log line; the journal's last entry names the step |
| a log line `adam-agent failed` | the whole cause chain, with none of the process's secrets |

A client is told a fixed sentence, never the cause. When a client says "internal error", read the worker's log.
`Corrupt` and `Internal` alert. The three retryable classes reach a client as the same sentence and exit 69 at boot:
the log tells them apart.
