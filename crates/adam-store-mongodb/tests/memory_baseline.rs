//! B1 of [ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
//! for the MongoDB memory: the server commands the driver starts per `Memory` operation (from the
//! driver's command events) and the latency (p50, p99, min).
//!
//! `#[ignore]`d, a measurement and not a test:
//!
//! ```sh
//! ADAM_TEST_MONGODB_URI=mongodb://127.0.0.1 cargo test -p adam-store-mongodb --features memory --test memory_baseline -- --ignored --nocapture
//! ```
//!
//! `ADAM_B1_N` sets the count of timed calls per operation (default 200). #![allow(clippy::unwrap_used, clippy::expect_used)] // a measurement asserts by unwrapping

use std::time::Instant;

use adam_memory::{
    Audience, LessonDraft, LessonProvenance, LessonSettings, Memory, MemoryScope, Scrubber,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use adam_store_mongodb::memory::MongoMemory;
use mongodb::Client;
use mongodb::event::EventHandler;
use mongodb::event::command::CommandEvent;
use mongodb::options::ClientOptions;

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
    let Some(uri) = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI") else {
        eprintln!("ADAM_TEST_MONGODB_URI is not set: nothing measured");
        return;
    };
    let n: usize = std::env::var("ADAM_B1_N")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(200);
    let db = format!("adam_b1_mem_{}", std::process::id());
    let counter = Arc::new(AtomicU64::new(0));
    let sink = Arc::clone(&counter);
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event: CommandEvent| {
        if let CommandEvent::Started(event) = event
            && !matches!(
                event.command_name.as_str(),
                "hello" | "isMaster" | "ismaster" | "ping" | "endSessions"
            )
        {
            sink.fetch_add(1, Ordering::Relaxed);
        }
    }));
    let client = Client::with_options(options).unwrap();
    let settings = LessonSettings::new(Scrubber::new(|text| text.to_owned()));
    let memory = MongoMemory::new(
        &client.database(&db),
        "b1_lessons",
        settings,
        MemoryScope::new("b1"),
    )
    .unwrap();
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
        for (i, audience) in audiences.iter().enumerate() {
            if op != 0 {
                // setup for recall and retire: the lesson exists
                memory.record(draft(audience, "root")).await.unwrap();
            }
            let before = counter.load(Ordering::Relaxed);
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
                commands = counter.load(Ordering::Relaxed) - before;
            }
            if i > 10 {
                times.push(elapsed);
            }
        }
        times.sort();
        rows.push((
            name,
            commands,
            times[times.len() / 2],
            times[times.len() * 99 / 100],
            times[0],
        ));
    }
    println!();
    println!("MongoDB standalone; {n} timed calls per operation after 10 warm-up and one counted");
    println!();
    println!("| operation | commands | p50 (µs) | p99 (µs) | min (µs) |");
    println!("|---|---:|---:|---:|---:|");
    for (name, commands, p50, p99, min) in rows {
        println!(
            "| {name} | {commands} | {} | {} | {} |",
            p50.as_micros(),
            p99.as_micros(),
            min.as_micros()
        );
    }
    client.database(&db).drop().await.unwrap();
}
