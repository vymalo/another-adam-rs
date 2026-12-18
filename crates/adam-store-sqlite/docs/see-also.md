# See also

  upgrades, and a file that is not a SQLite database is `Corrupt`.

```sh
cargo test -p adam-store-sqlite
```

## See also

[`adam-store-postgres`](../../adam-store-postgres/README.md) and
[`adam-store-mongodb`](../../adam-store-mongodb/README.md), the shared adapters;
[`adam-store-testkit`](../../adam-store-testkit/README.md); the [store adapters
reference](../../../docs/reference/store-adapters.md).

## The `rusqlite` range

The crate accepts `rusqlite` `>=0.38, <0.42` (ADR 0053, amended 2026-12-01), so an application that also links Servo
(0.38) or CrateStack (0.41) has one `libsqlite3-sys`. This repository's lock is on 0.41.1; CI job
`sqlite-rusqlite-minimum` runs the tests on 0.38.0. By hand:

```sh
cargo update -p rusqlite --precise 0.38.0   # also moves libsqlite3-sys to 0.36; `git checkout Cargo.lock` afterwards
cargo test -p adam-store-sqlite --features stronger
```

`trace_v2` is the one call that differs between the ends of the range (see the ADR), so it goes through a `fn`
pointer and a thread-local counter. A change that uses a newer `rusqlite` API must keep both ends building.
