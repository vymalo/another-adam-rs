# Read a stuck run: what the row says

Part of [read a run's state when it is stuck](../read-a-stuck-run.md).

| In `adam_runs` | It means | Do |
|---|---|---|
| `parked`, no `wake_at` | waiting for a person's answer or approval | answer it; nothing is wrong |
| `parked`, `wake_at` ahead | a timer, a wait for a child or remote task, or a model refusal the run waits out | wait. If the client sees `auth-required`, check the key or credential. A model that keeps refusing fails the run at `MODEL_PARK_LIMIT` ([environment](../../reference/environment.md)) |
| `runnable`, `wake_at` ahead | a transient failure, retrying after its backoff | wait; the last journal entry and logs give the cause. It fails when retries run out |
| `runnable`, no or expired lease, for long | no worker is taking it | [nobody takes it](nobody-takes-it.md) |
| `runnable`, lease ahead, `lease_owner` a gone pod | the worker died holding it | wait for the lease (30 s by default); any worker takes the step over |
| `runnable`, lease renewed, `version` and journal not moving | one step is long | [a long step](a-long-step.md) |
| `failed` | it ended with an error | read the head; [troubleshoot by error class](../troubleshoot-by-error-class.md) |
