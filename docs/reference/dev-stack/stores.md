# The local stack: stores and faults

| Service | Host address | What it is |
|---|---|---|
| `postgres` | `127.0.0.1:5432` | PostgreSQL 18.7 (the store's floor, pinned by tag and digest), database `adam_test`, user and password `postgres`. Volume `postgres-18-data`; a PostgreSQL 16 volume of an earlier stack is not upgraded: remove it |
| `mongodb` | `127.0.0.1:27017` | MongoDB 8.0 (the newer of CI's two), standalone; the store tests and the L2 memory suite (`adam-store-mongodb`, feature `memory`) |
| `redis` | `127.0.0.1:6379` | Redis 8.2 (pinned by tag and digest), AOF on (`appendfsync everysec`), `maxmemory-policy noeviction`, the durability a lesson store needs ([`adam-memory-redis`](../../../crates/adam-memory-redis/README.md)); the L2 memory suite only |
| `toxiproxy` (profile `faults`) | API `http://127.0.0.1:8474`; proxies `15432` (PostgreSQL), `17017` (MongoDB) | toxiproxy 2.13.0 (pinned, *verified 2026-12-03*): wire faults for the stronger tests ([testing](../../how-to/testing.md#faults-on-the-wire-and-kills)). The tests make the proxies over the API, forwarding to `postgres:5432` and `mongodb:27017` |
