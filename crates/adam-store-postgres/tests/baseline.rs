//! B1 of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md):
//! the measurement of the PostgreSQL store. For every `Store` operation of a fixed workload it
//! prints the statements the server executes per call (round trips: the client sends each call's
//! statement in one pipelined message) and the latency, p50 and p99, over a fixed count.
//!
//! It is **not** a test of behaviour: it is `#[ignore]`d, so no gate runs it. Run it with
//!
//! ```sh
//! ADAM_TEST_POSTGRES_URL=postgres://… cargo test -p adam-store-postgres --test baseline \
//!     -- --ignored --nocapture
//! ```
//!
//! and put the table it prints in the pull request and on the 0094 agent page. `ADAM_B1_N` sets the
//! count of timed calls per operation (default 200); `ADAM_B1_ASSERT=1` fails the run when an
//! operation takes more than one statement (needs `pg_stat_statements`); the feature `memory` adds
//! the memory's three calls.
//!
//! **Counting statements.** The server counts them, not the client: `pg_stat_statements` (its
//! module in `shared_preload_libraries`; the test runs `CREATE EXTENSION IF NOT EXISTS`) is reset
//! before one counted call per operation, and `calls` is summed after it. With the default
//! `pg_stat_statements.track = top` only the statements a client sends are counted, never those
//! inside a function, so a database function is **one**. A statement whose plan the connection
//! already has is not parsed again (every operation is run ten times before it is counted), and
//! the transaction control (`BEGIN`, `COMMIT`) of a call is counted as the statements they are.
//! Without the module the column reads `n/a` and the latencies are still measured.
//!
//! The workload is the same before and after a change, so the numbers compare: only the public
//! `Store` API is used. Each operation's untimed set-up (a run to commit to, a due run to claim)
//! runs before its timed call and is counted nowhere. The workload is `tests/b1/mod.rs`, which the
//! gate of ADR 0095 (`stronger_budgets.rs`, `budgets.toml`) runs as well.
#![allow(clippy::unwrap_used, clippy::expect_used)] // a measurement asserts by unwrapping

mod b1;
mod support;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a measurement, not a test: run with --ignored --nocapture (see the module doc)"]
async fn store_baseline() {
    let Some(url) = support::test_url() else {
        eprintln!("ADAM_TEST_POSTGRES_URL is not set: nothing measured");
        return;
    };
    let n: usize = std::env::var("ADAM_B1_N")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(200);
    let report = b1::run(&url, n).await;

    println!();
    println!(
        "server {}; {} timed calls per operation after {} warm-up and one counted; pool of 4; schema version {}",
        report.version,
        report.n,
        b1::WARMUP,
        adam_store_postgres::SCHEMA_VERSION
    );
    println!();
    println!("| operation | statements | p50 (µs) | p99 (µs) | min (µs) |");
    println!("|---|---:|---:|---:|---:|");
    for row in &report.rows {
        let statements = row
            .statements
            .map_or_else(|| "n/a".to_owned(), |n| n.to_string());
        println!(
            "| {} | {statements} | {} | {} | {} |",
            row.name,
            row.p50.as_micros(),
            row.p99.as_micros(),
            row.min.as_micros()
        );
    }

    // The gate of ADR 0094 (R1): one statement per operation. `ADAM_B1_ASSERT=1` fails the run when
    // a count is above one (a failed statement is not recorded, so `0` is the one refusal row).
    if std::env::var_os("ADAM_B1_ASSERT").is_some() && report.counting {
        let over: Vec<_> = report
            .rows
            .iter()
            .filter(|row| row.statements.is_some_and(|n| n > 1))
            .map(|row| format!("{}: {:?}", row.name, row.statements))
            .collect();
        assert!(over.is_empty(), "operations above one statement: {over:?}");
    }
}
