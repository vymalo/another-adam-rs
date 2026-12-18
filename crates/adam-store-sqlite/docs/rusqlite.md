# SQLite store: the `rusqlite` range

The crate accepts `rusqlite` `>=0.38, <0.42` (ADR 0053, amended 2026-12-01), so an application that links Servo (0.38)
or CrateStack (0.41) has one `libsqlite3-sys`. The lock is on 0.41.1. CI job `sqlite-rusqlite-minimum` tests 0.38.0.
By hand:

```sh
cargo update -p rusqlite --precise 0.38.0   # also moves libsqlite3-sys; `git checkout Cargo.lock` afterwards
cargo test -p adam-store-sqlite --features stronger
```

`trace_v2` differs across the range, so it goes through a `fn` pointer and a thread-local counter. A change that uses a
newer `rusqlite` API must keep both ends building.
