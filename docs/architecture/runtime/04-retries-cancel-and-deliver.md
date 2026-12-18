# Retries, cancel and deliver

* **Retries.** A transient step failure (or panic) commits `Runnable` with `wake_at = now + delay` and `attempt + 1`. The delay is the larger of the backoff and the error's `retry_after` (capped at 24 h). The policy is the failing step's own, else the runtime's. Failures count per step key. The run is `Failed` at that key's `max_attempts`. It is also `Failed` at 100 consecutive failures whatever the keys, or for a class the policy does not retry (ADR 0061).
* **A lease that lapses under a step.** The worker passes the run as `busy` in every `claim_due`, so the store never leases it to the same worker twice. Another worker may claim it; the CAS rejects the second commit.
* **Store trouble.** `Corrupt` and `Invalid` fail the run: an unreadable row is never leased. Any other class commits nothing and keeps the lease.
* **Cancel.** `Runtime::cancel` commits `Failed` with `cancelled: <reason>`. A running step hears it through its `CancelToken`: at once in the same process, within one poll from another. Model calls and commands listen.
* **Deliver.** `Runtime::deliver` appends to the inbox, and a `Parked` run becomes `Runnable` at once. A step that asked (`Ctx::reopen_on_arrival`, which `LlmAgent` does) is not committed `Done` past an unread message. A child's finished notice does not count.
* **Terminal states.** `Store::purge_finished` deletes `Done` and `Failed` runs with their journal. Its cutoff must be older than `SESSION_IDLE_DAYS`, or a session whose latest round was purged reads wrongly ([child runs](../../reference/child-runs.md)).
