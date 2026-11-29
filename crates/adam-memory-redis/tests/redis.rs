//! The adapter's own three cases: a stored value that is not a lesson is `Corrupt`, a dead port
//! is a `Transient` backend failure, and an empty scope is refused before any connection. The
//! last needs no Redis; the first two need no Redis unless they run.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use adam_cell::OnceCell;
use adam_core::testing::test_env;
use adam_error::{Classify, ErrorClass};
use adam_memory::{Audience, LessonSettings, Memory, MemoryError, MemoryScope, Scrubber};
use adam_memory_redis::RedisMemory;
use std::net::TcpListener;
use std::time::{SystemTime, UNIX_EPOCH};

/// The settings of the adapter under test: a scrubber that changes nothing.
fn settings() -> LessonSettings {
    LessonSettings::new(Scrubber::new(|text| text.to_owned()))
}

/// The key prefix of this test process, so a run never reads a previous run's keys.
fn prefix() -> &'static str {
    static PREFIX: OnceCell<String> = OnceCell::const_new();
    adam_cell::get_or_init(&PREFIX, || {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|since| since.as_nanos())
            .unwrap_or(0);
        format!("adam-memory-redis:{}:{}", std::process::id(), nanos)
    })
}

/// A value under a key the adapter owns that is not a `Lesson` makes `recall` answer `Corrupt`.
#[tokio::test]
async fn a_value_that_is_not_a_lesson_is_corrupt() {
    let Some(url) = test_env("ADAM_TEST_REDIS_URL") else {
        return;
    };
    let audience = Audience::new("corrupt");
    let memory = RedisMemory::open(&url, settings(), MemoryScope::new("corrupt-scope"))
        .expect("the URL parses")
        .with_key_prefix(prefix());
    // The key the adapter owns for this scope and audience: <prefix>:<scope bytes>:<scope>:<audience>.
    let key = format!(
        "{}:{}:corrupt-scope:corrupt",
        prefix(),
        "corrupt-scope".len()
    );
    let mut conn = redis::Client::open(url.as_str())
        .expect("the URL parses")
        .get_connection()
        .expect("a connection");
    redis::cmd("HSET")
        .arg(&key)
        .arg("a field this adapter never wrote")
        .arg("not a lesson")
        .exec(&mut conn)
        .expect("the junk lands");
    let error = memory
        .recall(&audience)
        .await
        .expect_err("a stored value that is not a lesson is corrupt");
    assert!(matches!(error, MemoryError::Corrupt { .. }), "{error}");
}

/// An adapter configured with an empty scope refuses `recall` and `retire` before any
/// connection: the case needs no server and runs with no URL configured.
#[tokio::test]
async fn an_empty_scope_is_refused_before_any_connection() {
    // The address is never reached: the refusal comes before any connection is opened.
    let memory = RedisMemory::open("redis://127.0.0.1:1/", settings(), MemoryScope::new(""))
        .expect("the URL parses");
    let audience = Audience::new("x");
    let error = memory
        .recall(&audience)
        .await
        .expect_err("an empty scope is refused");
    assert!(
        matches!(
            error,
            MemoryError::EmptyField {
                field: "memory scope"
            }
        ),
        "{error}"
    );
    let error = memory
        .retire(&audience, "anything")
        .await
        .expect_err("an empty scope is refused");
    assert!(
        matches!(
            error,
            MemoryError::EmptyField {
                field: "memory scope"
            }
        ),
        "{error}"
    );
}

/// A URL pointing at a closed port answers a backend failure whose class is `Transient`.
#[tokio::test]
async fn a_dead_port_is_a_transient_backend_failure() {
    // Bind a loopback port, read it and drop the listener: the port is closed, no server needed.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let port = listener.local_addr().expect("the address").port();
    drop(listener);
    let memory = RedisMemory::open(
        format!("redis://127.0.0.1:{port}"),
        settings(),
        MemoryScope::new("transient"),
    )
    .expect("the URL parses");
    let error = memory
        .recall(&Audience::new("nobody"))
        .await
        .expect_err("the port is closed");
    assert!(matches!(error, MemoryError::Backend { .. }), "{error}");
    assert_eq!(error.class(), ErrorClass::Transient);
}

// --- D1: the scripts (ADR 0094) ---------------------------------------------------------------

use adam_memory_testkit::lesson_draft;
use std::sync::Arc;

/// An adapter with a limit of `limit` over its own scope and the test process's key prefix.
fn limited(url: &str, scope: &str, limit: usize) -> Arc<RedisMemory> {
    let mut settings = settings();
    settings.limits.lessons_per_audience = limit;
    Arc::new(
        RedisMemory::open(url, settings, MemoryScope::new(scope))
            .expect("the URL parses")
            .with_key_prefix(prefix()),
    )
}

/// Sixteen writers record sixteen different lessons on one audience whose limit is four: four are
/// stored, twelve are refused `AudienceFull`, the audience serves exactly four. One script call
/// counts and writes, so no writer passes the count while another is writing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixteen_writers_on_one_audience_stay_within_its_limit() {
    let Some(url) = test_env("ADAM_TEST_REDIS_URL") else {
        return;
    };
    let memory = limited(&url, "limit-16", 4);
    for round in 0..5 {
        let audience = Arc::new(Audience::new(format!("limit-{round}")));
        let mut writers = Vec::new();
        for i in 0..16 {
            let memory = Arc::clone(&memory);
            let audience = Arc::clone(&audience);
            writers.push(tokio::spawn(async move {
                memory
                    .record(lesson_draft(&audience, &format!("lesson {i}")))
                    .await
            }));
        }
        let (mut stored, mut full) = (0, 0);
        for writer in writers {
            match writer.await.expect("a writer task does not panic") {
                Ok(_) => stored += 1,
                Err(MemoryError::AudienceFull { limit }) => {
                    assert_eq!(limit, 4);
                    full += 1;
                }
                Err(other) => panic!("round {round}: {other:?}"),
            }
        }
        assert_eq!((stored, full), (4, 12), "round {round}");
        assert_eq!(memory.recall(&audience).await.expect("recall").len(), 4);
    }
}

/// A server that lost its scripts (a restart, `SCRIPT FLUSH`) answers `NOSCRIPT`; the client loads
/// the script and calls again, and the caller sees nothing.
#[tokio::test]
async fn a_flushed_script_cache_is_loaded_again() {
    let Some(url) = test_env("ADAM_TEST_REDIS_URL") else {
        return;
    };
    let memory = limited(&url, "flush", 4);
    let audience = Audience::new("flush");
    memory
        .record(lesson_draft(&audience, "before the flush"))
        .await
        .expect("the first call loads the script");
    let mut conn = redis::Client::open(url.as_str())
        .expect("the URL parses")
        .get_connection()
        .expect("a connection");
    redis::cmd("SCRIPT")
        .arg("FLUSH")
        .exec(&mut conn)
        .expect("the flush");
    memory
        .record(lesson_draft(&audience, "after the flush"))
        .await
        .expect("NOSCRIPT is answered by a load and a second call");
    memory
        .retire(&audience, "after the flush")
        .await
        .expect("the retire script is loaded again too");
    assert_eq!(memory.recall(&audience).await.unwrap().len(), 1);
}

/// A rewrite keeps the creation time, a retirement changes nothing but the state and the times,
/// and a fresh approval serves a retired lesson again: the scripts edit the stored text, so the
/// other fields must come back exactly as written (an empty list stays a list).
#[tokio::test]
async fn the_scripts_keep_the_stored_lesson_whole() {
    let Some(url) = test_env("ADAM_TEST_REDIS_URL") else {
        return;
    };
    let memory = limited(&url, "whole", 4);
    let audience = Audience::new("whole");
    let first = memory
        .record(lesson_draft(&audience, "the cause"))
        .await
        .expect("record");
    let again = memory
        .record(lesson_draft(&audience, "the cause"))
        .await
        .expect("record again");
    assert_eq!(again.created, first.created, "the creation time is kept");
    let retired = memory.retire(&audience, "the cause").await.expect("retire");
    assert_eq!(retired.state, adam_memory::LessonState::Retired);
    assert!(retired.retired_at.is_some());
    assert_eq!(retired.created, first.created);
    assert_eq!(retired.remedy, first.remedy);
    assert_eq!(retired.anchors, first.anchors);
    assert_eq!(retired.provenance, first.provenance);
    let twice = memory
        .retire(&audience, "the cause")
        .await
        .expect("retire twice");
    assert_eq!(twice, retired, "a retired lesson is answered as stored");
    let revived = memory
        .record(lesson_draft(&audience, "the cause"))
        .await
        .expect("a fresh approval");
    assert_eq!(revived.created, first.created);
    assert!(revived.retired_at.is_none());
    assert_eq!(memory.recall(&audience).await.unwrap().len(), 1);
    assert!(matches!(
        memory.retire(&audience, "nothing like it").await,
        Err(MemoryError::LessonNotFound(_))
    ));
}
