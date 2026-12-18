# The model gateway (4)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_URGENCY_FALLBACK` | what a model call does when its client cannot serve the urgency it asked for: `nearest` runs it at the nearest more *immediate* level that is served (never a lazier one), writes a log line and puts a note in the usage report that says what was `asked` and what was `served`; `fail` refuses it with class `Unsupported` (a firing of a schedule then fails when the client serves only the stream, which is what `MODEL_BACKGROUND_WINDOW=off` gives; a person's turn never does). Any other word is exit 78 | `nearest` |
| `MODEL_URGENCY_RETENTION` | whether a model call may be served by a mechanism that keeps data at the provider (OpenAI background mode, a batch's output files): `allow`, or `forbid` to never choose one. Any other word is exit 78 | `allow` |
