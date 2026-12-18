# API at a glance

**It is a latency optimisation, and nothing more.** `NOTIFY` is at most once and
not durable. Correctness rests on the store's compare-and-swap, the workers'
polling (which stays on) and the durable `Runtime::view`; a run completes with
this crate removed, only later.

## API at a glance
