# Concurrency (3)

One connection is shared by every call: a multiplexed async connection opened by the first call and dropped
after a connection error, so the next call opens another. (`redis` gains its `script` feature in the
workspace manifest for `Script`.)

Tests: `tests/conformance.rs` (the suite), `tests/redis.rs` (the audience limit under writers is `the_audience_limit_holds_under_writers` of `memory_races!`, in `stronger_memory`;
`a_flushed_script_cache_is_loaded_again`, `the_scripts_keep_the_stored_lesson_whole`, and the adapter's own
failure cases). Redis 7.0 and 8.2 were run. `tests/baseline.rs` (`#[ignore]`d, B1 of ADR 0094): client round trips and server commands per operation (from `INFO commandstats`: run it against a server nothing else uses), latency (p50, p99, min) and the bytes a stored lesson takes; `ADAM_TEST_REDIS_URL=… cargo test -p adam-memory-redis --test baseline -- --ignored --nocapture`.
