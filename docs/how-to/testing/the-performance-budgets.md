# Testing: the performance budgets

Part of [the stronger tests](the-stronger-tests.md).

`crates/adam-store-postgres/tests/budgets.toml` holds, per PostgreSQL store operation, the **exact** number of
statements one call runs and a **latency ratio** to `load_run`. The target `stronger_budgets` runs the B1 workload and
fails with the operation, the budget and the measure. Latency is read twice and the better pass counts; it is red only
when both exceed the ratio. The p99 is printed, not gated.

It needs a PostgreSQL with `pg_stat_statements`, which the compose server lacks:

```sh
docker run -d --name pgstat -p 127.0.0.1:5433:5432 -e POSTGRES_PASSWORD=postgres -e POSTGRES_DB=adam_test \
  postgres:18.7@sha256:64c8b0d31e4ab6ea665e8426ea406a94bf52de3c05b3a4a8bf713704eefa9328 \
  -c shared_preload_libraries=pg_stat_statements
ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@127.0.0.1:5433/adam_test cargo xtask ci stronger --only budgets
```

Without the module the target **skips**; `ADAM_TEST_REQUIRE_PG_STAT=1` (set by `--only budgets`) makes that a
failure. `--quick` checks statements only. Nothing else may use that server while it measures. A budget changes only
in a pull request that says why, and never rises to get a run through. CI's job `budgets` starts that server itself.
