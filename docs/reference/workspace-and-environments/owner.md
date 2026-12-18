# Run owner and adoption

The store keeps the **owner** of a run beside its lease (`runs.owner`). The first pinned claim sets it; a release or a commit
never clears it.

| Event | Owner |
|---|---|
| `create_run` | unowned |
| `claim_due` with `Any` | ignored (stays unowned or as it was) |
| first `claim_due` with `Pinned` | the claiming worker |
| `claim_due` by the owner, or with `Any` | unchanged |
| `claim_due` with `Pinned` by another worker, once the owner's lease ran out | that worker |
| `commit_run`, `release_lease` | kept |
| `purge_finished` | the run is gone |

While the owner's lease is live, another pinned worker's `claim_due` finds no lease on the run.

**A pinned run whose owner is gone is adopted.** A lease that ran out means the owner did not renew or release it, so the
next pinned claim takes the run and becomes its owner. The new owner does not have the old one's files. Keep worker ids
stable so a restart does not cost a run its workspace.
