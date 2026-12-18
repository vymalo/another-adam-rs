# Troubleshoot: when it is a bug

Part of [troubleshoot by error class](../troubleshoot-by-error-class.md).

For `Internal`, `Corrupt` or an `Unsupported` you cannot explain, collect:

* the build (the card's `version` names the commit);
* the `adam-agent failed` line with its cause chain;
* the run id and the journal's last step.

Read the log for a secret and remove it first. Report a vulnerability [privately](../../../SECURITY.md).