# The model gateway (7)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_JOB_MAX_WAIT` | the most a run waits on one provider job (ADR 0098, slice D4), whole seconds or a number with `s`, `m`, `h` or `d`, from 60s to 30d, measured from the job's journaled first park, so a restart does not reset it. Past it the job is cancelled and the call is made again one level more immediate, with a warning in the log and no note in the usage report. Unset is the mechanism's own window (24h for a batch). Without `MODEL_BATCH` or `MODEL_BACKGROUND_WINDOW`, it is exit 78 | the provider's window |
| `MODEL_PEAK_HOURS` | the upstream's peak hours, so a deferred model call waits for them to end (ADR 0098, slice D8). Details follow the table. | unset (no off-peak mechanism) |
| `MODEL_PROVIDER` | which provider's own terms the endpoint is held to (ADR 0098, slice D6): `deepinfra`, `openrouter` or `together`. Details follow the table. | unset (nothing narrows the client) |
