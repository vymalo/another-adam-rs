# adam-memory-redis

The L2 [`Memory`](../adam-memory/README.md) port on Redis: the lessons that held across L1 scopes,
shared across sessions. Redis here is **L2, a store and not an L1 cache** ([ADR 0081] decision 2):
a database reached over the network is L2 even when one agent alone uses it, so this adapter
implements `Memory` and never `SiMemory`. Within the adapter's configured `MemoryScope`, a lesson is
keyed by its audience and its root cause, and two scopes on one Redis never see each other's
lessons (decision 4).

[ADR 0081]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md

The rules that decide what a lesson may hold — the scope validation, the scrub, the redaction
marker, the address check, the bounds — are `adam-memory`'s own, through
`prepare`, so this adapter and the in-process reference enforce the same rules and
the same suite proves both. Every call validates the configured scope and the audience first,
before a key is built or a connection opened: an empty one is refused, not read. A retired lesson
is kept and no longer served (decision 10): nothing is deleted.

`MEMORY_URL=redis://…` (or `rediss://…` over TLS) selects this adapter in `adam-agent` and `adam-coder`
(scope: the agent's name); `open` only parses the URL and the first call connects, so the deployment's Redis needs the
durability settings below.

## Keys

One Redis hash per `(scope, audience)`:

```text
<prefix>:<scope_len>:<scope>:<audience>     (prefix "adam-memory:v1" by default)
```

The field is the lesson's stored (scrubbed) root cause, the value the lesson as JSON. The length
prefix makes the scope unambiguous whatever bytes it or the audience hold, so two adapters with
two scopes over one Redis never share a hash, and the audience is the rest of the key. Override the
prefix with `with_key_prefix` when one Redis is shared with other applications.

## Evidence

`RedisEvidence` is the L2 [`Evidence`](../adam-memory/README.md) port (ADR 0093 decision 3, ADR 0096) on the same server: one
hash per configured scope, `<prefix>:ev:<scope_len>:<scope>`, whose field is the promotion id and the L1 scope's label and whose
value is the record as JSON. `submit` is one Lua script call (the bound, then `HSET`), `gather` one `HVALS` filtered on
`last_observed` in Rust. The durability notes below apply to it. A tombstone is a field `!<promotion id>` of the same hash; `forget` is one Lua script call. `tests/evidence_conformance.rs` runs `evidence_conformance!`
against it (`ADAM_TEST_REDIS_URL`).

## Concurrency

`Memory` is an async port (ADR 0093 decision 1), and the adapter uses the client's async API (`redis`
with `tokio-rustls-comp`) directly: it owns no runtime and blocks no thread.

`forget` is one `HDEL` of the lesson's field (atomic on the server; a retired lesson goes too). `record` and `retire` are **one Lua script call each** ([ADR 0094](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0094-the-adapters-are-thin-and-every-store-operation-is-a-database-procedure.md)
D1), atomic on the server: the script counts what the audience serves, checks the bound, keeps the creation
time and writes one field, so there is no `WATCH`, no retry loop and no read-modify-write in Rust. The
audience's hash is the script's only key, passed in `KEYS`, so the scripts are valid on a cluster. A script is
hashed when the adapter is built and called with `EVALSHA`; a server without it (a restart, `SCRIPT FLUSH`)
answers `NOSCRIPT`, the client runs `SCRIPT LOAD` and calls again. `FUNCTION` (Redis 7) is not used, so older
servers and Valkey work (*unverified* for Valkey). `recall` is one `HVALS`. The scripts do not re-encode a
lesson (Lua's JSON turns an empty list into an object): Rust sends the lesson's JSON, the script reads
`state`, `created` and `updated` with `cjson` and edits the stored text by exact replacement, and the answer is
parsed back into a `Lesson`. A script that does not find the text it expects answers `Corrupt`.

One connection is shared by every call: a multiplexed async connection opened by the first call and dropped
after a connection error, so the next call opens another. (`redis` gains its `script` feature in the
workspace manifest for `Script`.)

Tests: `tests/conformance.rs` (the suite), `tests/redis.rs` (the audience limit under writers is `the_audience_limit_holds_under_writers` of `memory_races!`, in `stronger_memory`;
`a_flushed_script_cache_is_loaded_again`, `the_scripts_keep_the_stored_lesson_whole`, and the adapter's own
failure cases). Redis 7.0 and 8.2 were run. `tests/baseline.rs` (`#[ignore]`d, B1 of ADR 0094): client round trips and server commands per operation (from `INFO commandstats`: run it against a server nothing else uses), latency (p50, p99, min) and the bytes a stored lesson takes; `ADAM_TEST_REDIS_URL=… cargo test -p adam-memory-redis --test baseline -- --ignored --nocapture`.

## Usage

```rust
use adam_memory::{LessonSettings, MemoryScope, Scrubber};
use adam_memory_redis::RedisMemory;

let settings = LessonSettings::new(Scrubber::new(|text| text.to_owned()));
let memory = RedisMemory::open(
    "redis://127.0.0.1:6379",
    settings,
    MemoryScope::new("release-1"),
) // a URL that does not parse is refused here, not at the first lesson
.expect("the URL parses");
```

Every `RedisError` becomes a `MemoryError::Backend` (class `Transient`: an unreachable memory is a
transient tool error and the run goes on without it, ADR 0081 decision 12), except a `WRONGTYPE`
reply on a key the adapter owns, which is `MemoryError::Corrupt`: a value this adapter does not own
the shape of.

## Durability

Redis is a cache until its deployment says otherwise. A lesson store needs two settings the
adapter **documents and does not enforce** — it cannot reach the server's configuration:

* `appendonly yes` with `appendfsync everysec` (or `always` for less window at the cost of
  latency). Without AOF, a restart can lose the lessons since the last snapshot.
* `maxmemory-policy noeviction`. An eviction policy would **silently drop lessons** instead of
  refusing a write, which breaks decision 10's "kept, not deleted" without any error: bound
  checks refuse a full audience, so the server should refuse a full memory the same way.

The local stack's `redis` service ships exactly these settings (`compose.yaml`). `rediss://` works
through the bundled webpki roots (`tls-rustls-webpki-roots`).

## Tests

```sh
ADAM_TEST_REDIS_URL=redis://127.0.0.1:6379 cargo test -p adam-memory-redis
```

The suite is the async [`memory_conformance!`](../adam-memory-testkit/README.md) (`#[tokio::test]` cases), against a real Redis: two
configured scopes over one server for the decisive two-scope case. It is skipped when
`ADAM_TEST_REDIS_URL` is unset, unless `ADAM_TEST_REQUIRE_DB=1` (then it fails); CI sets the flag.
Every test process writes under its own key prefix, so a run never reads a previous run's lessons.
`tests/redis.rs` adds the adapter's own three `#[tokio::test]` cases: a stored value that is not a lesson is
`Corrupt`, a dead port is a `Transient` backend failure, and an empty configured scope is refused
by `recall` and `retire` before any connection (that case needs no Redis and runs with no URL
configured).

## Tests: the memory model and races (ADR 0095, T6)

`tests/stronger_memory.rs` (feature `stronger`, needs `ADAM_TEST_REDIS_URL`; a missing one fails under `ADAM_TEST_REQUIRE_DB=1`) plays random sequences of
`RedisMemory` against the reference model of `Memory` and starts 32 writers on two adapters (the audience limit, the last free slot, a retried record, a record
against a retire, concurrent retirements, two scopes). `sh tools/stronger-tests.sh --only redis` runs it.

## A new required method

`Memory` is a port: a new required method breaks every implementer. Say so in the pull request and
here (CLAUDE.md rule 2). The suite in `adam-memory-testkit` is what proves an implementation.

ADR 0093 slice S1 made `Memory` async: `RedisMemory` now awaits the client, and the workspace's `redis`
dependency gained `tokio-rustls-comp`.
