# What a program sees, and what it does not

- **The environment is empty**, then `PATH`, `HOME`, `LANG`, `TMPDIR` (and `SystemRoot`, `TEMP`, `USERPROFILE` on Windows),
  then variables the deployment configures. Never a model key, a database URL or an A2A token.
- **Payloads are scrubbed** with the deployment's redactor. A rewrite that would touch a scrubbed span is refused, so a
  program cannot put a redaction marker back into a real call.
- **stderr is logged**, scrubbed, at debug level.
- **No run context:** no store, history, model or secret.
- **Working directory:** an empty private directory (mode 0700, removed when the program goes), unless the deployment names
  one.
- **Actions are not built yet.** A reply with a non-empty `actions`, deciding or observing, is refused (`Unsupported`), not
  ignored (ADR 0050, slice H1d).
