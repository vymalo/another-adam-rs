# A run parked on a provider's job

ADR 0098, slice D3. `LlmAgentBuilder::urgency(Urgency)` (default `Interactive`) says how long model calls may wait. `urgency_policy` sets the deployment's ceiling, fallback and retention. `job_poll(Duration)` sets the least wait between polls (60 s).

When `adam_model::resolve` picks a mechanism other than the stream and the client has `jobs()`, the turn's call is a job. The key is `<run>/model:<turn>`.

| Step | What happens |
|---|---|
| submit | In step `model:<turn>`: `find(key)` if the client can look up by key, else `submit(key, ..)`. The step records `{"job": {"key","id","scope","mechanism","seen"}}` (a pending call, not an error) |
| park | `Conversation::model_job` (`turn`, `key`, `id`, `scope`, `polls`, `parked_since`, `wake_at`) at `/model_job`. The run sleeps until `ctx.now` plus the poll interval, or the provider's hint if longer |
| wake | The step runs again and polls once: pending parks again; done is the call's answer; failure is the call's failure; `Cancelled` fails the run; `Expired` escalates |

Escalation, cancel, crashes and tiers: [when a job expires](model-job-escalation.md).
