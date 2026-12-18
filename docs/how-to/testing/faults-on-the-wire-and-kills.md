# Testing: faults on the wire and kills

Part of [the stronger tests](the-stronger-tests.md).

`stronger_proxy_faults` and `stronger_kills` (PostgreSQL and MongoDB) put [toxiproxy](https://github.com/Shopify/toxiproxy)
between the store and its database, and kill the database. They cut and restart a server: use **databases of their
own**, never a shared one.

```sh
docker compose --profile faults up -d --wait          # toxiproxy beside the databases
export ADAM_TEST_TOXIPROXY_URL=http://127.0.0.1:8474
export ADAM_TEST_POSTGRES_UPSTREAM=postgres:5432 ADAM_TEST_MONGODB_UPSTREAM=mongodb:27017   # as toxiproxy sees them
export ADAM_TEST_POSTGRES_CONTAINER=$(docker compose ps -q postgres) ADAM_TEST_MONGODB_CONTAINER=$(docker compose ps -q mongodb)
cargo xtask ci stronger --only faults
```

Proxies listen on 15432 (PostgreSQL) and 17017 (MongoDB): `ADAM_TEST_POSTGRES_PROXY_PORT`,
`ADAM_TEST_MONGODB_PROXY_PORT`. Without `ADAM_TEST_TOXIPROXY_URL` a test skips; `ADAM_TEST_REQUIRE_TOXIPROXY=1` (set
by `--only faults`) makes that a failure. `ADAM_TEST_CONTAINER_CLI` picks `docker` or `podman`.
`ADAM_TEST_PROXY_SCRIPTS` sets the generated sweeps (default 2). The stores have no deadline on a stalled
connection; the stall tests give the call 300 ms. CI's job `faults` starts the servers with `docker run`.

[What each test cuts and what must hold](the-fault-cases.md).
