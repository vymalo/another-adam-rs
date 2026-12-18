# Troubleshoot: what the runtime does with a class

Part of [troubleshoot by error class](../troubleshoot-by-error-class.md).

![The retryable classes wait and retry](what-the-runtime-does.svg)

The other classes fail the run with the reason. `Corrupt` and `Internal` also alert.

A step retries five times by default, waiting one second and doubling to a minute. A tool or folder can set its own
policy ([retry](../../reference/errors/retry.md)). A store error met while stepping is decided by class too: `Corrupt`
and `Invalid` fail the run; any other leaves it to its lease. In the coder, a permanent **tool** failure is not a
failed run: the model is told and goes on.
