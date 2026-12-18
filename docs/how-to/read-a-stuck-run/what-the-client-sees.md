# Read a stuck run: what the client sees

Part of [read a run's state when it is stuck](../read-a-stuck-run.md).

Look in this order:

1. the client's view ([how to ask](../../reference/a2a-server.md));
2. the run's row in the store (status, timer, lease, owner, age);
3. the journal's last step and time;
4. the logs of the worker that holds the lease.

| The client sees | The row is | So |
|---|---|---|
| `submitted` | runnable, version 1, no lease | nobody has taken it yet |
| `working` | runnable, or parked with a timer | a worker has it, or it waits for a time |
| `input-required` | parked, no wake timer (usually no `wake_at`; *unverified* as a rule of thumb) | it waits for a person's message or approval: **not stuck** |
| `auth-required` | parked on the model after HTTP 401 or 403 | **the model key or gateway credential is refused:** check it; waiting will not help |
| `completed` | done | finished |
| `failed` | failed | finished with an error, in the run |
| `canceled` | failed, error starts `cancelled:` | someone cancelled it |

A front (`ROLE=control-plane`) only starts, delivers and cancels runs: its task stays `submitted` until a worker
claims it.
