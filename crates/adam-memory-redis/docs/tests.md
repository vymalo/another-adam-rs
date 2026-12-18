# Tests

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
