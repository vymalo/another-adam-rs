# adam-llm-agent: when a job expires or waits too long

Part of [a run parked on a job](model-jobs.md).

- **Expired.** `JobPoll::Expired` (a batch past its window) is no failure. The call is made again one level more immediate (`Urgency::more_immediate`), as `adam_model::resolve` serves that level under the deployment's policy. A job mechanism is submitted under `<old key>/up:<level>` and the run parks on it: `model_job` holds the new job and `polls` restarts. The stream is awaited in the step. The warning target is `adam_llm_agent::model_job`. With no level left the call fails as transient. An expired job is never cancelled.
- **Too long.** `UrgencyPolicy::job_max_wait` (else the mechanism's declared window) caps one job's wait, measured from `model_job.parked_since`. That field is journaled, so a restart keeps it. A wake that finds the job still pending past the cap **cancels it** (best effort, a failure is a warning) and escalates as above. A job already finished is taken. The new job's cap starts at its own first park.
- **Cancel.** `Agent::on_cancelled` cancels the job in `model_job`, once per cancel commit.
