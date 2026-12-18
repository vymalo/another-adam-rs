# The run lifecycle

`RunStatus` (`crates/adam-core/src/store/mod.rs`) has four values: `Runnable`, `Parked`, `Done`, `Failed`.

![Run states. Start makes a Runnable run. Runnable and Parked move to each other. Done and Failed are final.](img/run-states.svg)

A `Runnable` run also loops on itself. That happens on `Continue` (next turn), a transient error with tries left, or an expired lease another worker re-claims. It also happens when a new message interrupts a `Park`. It fails on `Permanent`, `NonDeterminism`, store `Corrupt` or `Invalid`, an unreadable state envelope, or tries used up.

## The lease

![Lease states: unleased, leased, expired.](img/lease-states.svg)

A leased run renews its lease every ttl/3 while the step runs. The lease is separate from the run's status. A pinned claim goes to the run's owner, or to any pinned worker once the owner's lease ran out.

## What makes a run due

`sched_at` comes from status and `wake_at` (`adam_core::store::sched_at`).

| Status | `wake_at` | Due |
|---|---|---|
| runnable | none | now |
| runnable | set | at `wake_at` (retry backoff) |
| parked | set | at `wake_at` (timers, `ctx.sleep`) |
| parked | none | never; committed back to runnable (approval, message) |
| done, failed | none | never |
