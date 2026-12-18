# Pool

the same value in every backend (ADR 0051).
The guarantee table is in the [store adapters reference](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#how-each-adapter-keeps-the-contract).

Time columns (`wake_at`, `sched_at`, `lease_until`, `created_at`, `updated_at`, `recorded_at` and
the push scheduling fields) are `TIMESTAMPTZ`. `adam_core::time::Timestamp` is a `jiff::Timestamp`
newtype, and `postgres-types`' `with-jiff-0_2` feature binds it natively: microseconds since 2000,
the same bytes chrono wrote (ADR 0057).
There is no bridge type: the store converts at the edge (`t.0` to bind, `Timestamp(at)` to read).

## Pool
