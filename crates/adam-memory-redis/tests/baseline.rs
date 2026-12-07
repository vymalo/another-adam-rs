//! B1 of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
//! for the Redis memory: the commands the server runs per `Memory` operation (the delta of
//! `INFO commandstats`, `info` itself excluded), the latency (p50, p99, min) and the bytes a
//! stored lesson takes (`used_memory`).
//!
//! `#[ignore]`d, a measurement and not a test:
//!
//! ```sh
//! ADAM_TEST_REDIS_URL=redis://127.0.0.1 cargo test -p adam-memory-redis --test baseline -- --ignored --nocapture
//! ```
//!
//! `ADAM_B1_N` sets the count of timed calls per operation (default 200). Run it against a server
//! nothing else uses: the counts are the server's.
#![allow(clippy::unwrap_used, clippy::expect_used)] // a measurement asserts by unwrapping

use std::time::Instant;

use adam_memory::{
    Audience, LessonDraft, LessonProvenance, LessonSettings, Memory, MemoryScope, Scrubber,
};
use adam_memory_redis::RedisMemory;

fn calls(conn: &mut redis::Connection) -> u64 {
    let text: String = redis::cmd("INFO")
        .arg("commandstats")
        .query(conn)
        .expect("info");
    text.lines()
        .filter(|line| line.starts_with("cmdstat_") && !line.starts_with("cmdstat_info:"))
        .filter_map(|line| {
            line.split("calls=")
                .nth(1)?
                .split(',')
                .next()?
                .parse::<u64>()
                .ok()
        })
        .sum()
}

/// The calls of one command in `INFO commandstats` (`evalsha` is what a script costs the client).
fn calls_of(conn: &mut redis::Connection, name: &str) -> u64 {
    let text: String = redis::cmd("INFO")
        .arg("commandstats")
        .query(conn)
        .expect("info");
    let prefix = format!("cmdstat_{name}:");
    text.lines()
        .find_map(|line| {
            line.strip_prefix(prefix.as_str())?
                .split("calls=")
                .nth(1)?
                .split(',')
                .next()?
                .parse::<u64>()
                .ok()
        })
        .unwrap_or(0)
}

fn used_memory(conn: &mut redis::Connection) -> u64 {
    let text: String = redis::cmd("INFO").arg("memory").query(conn).expect("info");
    text.lines()
        .find_map(|line| line.strip_prefix("used_memory:")?.trim().parse().ok())
        .expect("used_memory")
}

fn draft(audience: &Audience, root: &str) -> LessonDraft {
    LessonDraft::new(
        audience.clone(),
        root,
        LessonProvenance::new(["scope-a", "scope-b"], "the reviewer"),
    )
    .remedy("restart the worker")
    .rationale("the lease had expired")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "a measurement, not a test: run with --ignored --nocapture (see the module doc)"]
async fn memory_baseline() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_REDIS_URL") else {
        eprintln!("ADAM_TEST_REDIS_URL is not set: nothing measured");
        return;
    };
    let n: usize = std::env::var("ADAM_B1_N")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(200);
    let prefix = format!(
        "b1:{}:{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut conn = redis::Client::open(url.as_str())
        .unwrap()
        .get_connection()
        .unwrap();
    let settings = LessonSettings::new(Scrubber::new(|text| text.to_owned()));
    let memory = RedisMemory::open(&url, settings, MemoryScope::new("b1"))
        .unwrap()
        .with_key_prefix(prefix.clone());
    let memory = &memory;
    // One audience per timed call (the limit is per audience), so every record is a new lesson.
    let audiences: Vec<Audience> = (0..n + 11)
        .map(|i| Audience::new(format!("aud-{i}")))
        .collect();
    let audiences = &audiences;
    let mut rows = Vec::new();
    for (name, op) in [
        ("record (a new lesson)", 0),
        ("recall (one lesson)", 1),
        ("retire", 2),
    ] {
        // warm-up: ten calls, one counted
        let mut times = Vec::new();
        let mut commands = 0;
        let mut round_trips = 0;
        let mem_before = used_memory(&mut conn);
        for (i, audience) in audiences.iter().enumerate() {
            if op != 0 {
                // setup for recall and retire: the lesson exists
                memory.record(draft(audience, "root")).await.unwrap();
            }
            let before = calls(&mut conn);
            let evals = calls_of(&mut conn, "evalsha");
            let started = Instant::now();
            match op {
                0 => {
                    memory.record(draft(audience, "root")).await.unwrap();
                }
                1 => {
                    assert_eq!(memory.recall(audience).await.unwrap().len(), 1);
                }
                _ => {
                    memory.retire(audience, "root").await.unwrap();
                }
            }
            let elapsed = started.elapsed();
            if i == 10 {
                commands = calls(&mut conn) - before;
                let evals = calls_of(&mut conn, "evalsha") - evals;
                // a script's inner commands are the server's, the client sent one call
                round_trips = if evals > 0 { evals } else { commands };
            }
            if i > 10 {
                times.push(elapsed);
            }
        }
        times.sort();
        let per =
            (used_memory(&mut conn).saturating_sub(mem_before)) / (u64::try_from(n + 11).unwrap());
        rows.push((
            name,
            round_trips,
            commands,
            times[times.len() / 2],
            times[times.len() * 99 / 100],
            times[0],
            per,
        ));
    }
    println!();
    println!("Redis; {n} timed calls per operation after 10 warm-up and one counted");
    println!();
    println!(
        "| operation | client round trips | server commands | p50 (µs) | p99 (µs) | min (µs) | bytes per call (used_memory) |"
    );
    println!("|---|---:|---:|---:|---:|---:|---:|");
    for (name, round_trips, commands, p50, p99, min, per) in rows {
        println!(
            "| {name} | {round_trips} | {commands} | {} | {} | {} | {per} |",
            p50.as_micros(),
            p99.as_micros(),
            min.as_micros()
        );
    }
    let keys: Vec<String> = redis::cmd("KEYS")
        .arg(format!("{prefix}*"))
        .query(&mut conn)
        .unwrap();
    for key in keys {
        redis::cmd("DEL").arg(key).exec(&mut conn).unwrap();
    }
}
