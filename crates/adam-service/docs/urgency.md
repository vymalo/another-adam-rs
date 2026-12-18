# adam-service: urgency and background window

`MODEL_BACKGROUND_WINDOW` (`off`, `soonest`, `2h` or `8h`; default `off`; ADR 0098 D10) becomes
`ModelConfig::background_window`. `ModelConfig::client` passes it to `ResponsesClient::with_background_window`, so a
deferred call is served as an OpenAI background response. Without it nothing is deferred, and a firing of a schedule
runs as a chat turn, with a log line and a usage note.

Any other word, or a window on a wire other than `responses`, is a startup problem (exit 78). `ModelConfig` gained the
public field `background_window`: a literal needs `background_window: None`.

`ModelConfig::urgency` (`MODEL_URGENCY_*`) is what the binaries give every agent (`BoundDef::urgency_policy`).

- `MODEL_JOB_MAX_WAIT` becomes `urgency.job_max_wait`: the most a run waits on one provider job. `LlmAgent` enforces
  it: the job is cancelled and the call escalates.
- `MODEL_URGENCY_DEFERRED_ORDER` (`tier-first`, default, or `off-peak-first`) becomes `urgency.deferred_order`: which
  of the service tier and `MODEL_PEAK_HOURS` a deferred call tries first. With `off-peak-first`, a call inside the
  peak hours parks instead of making the tier request. Any other word is a startup problem.
- `UrgencyPolicy` gained `job_max_wait` and `deferred_order`: a literal needs them.
