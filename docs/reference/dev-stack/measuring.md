# Measuring a run's writes

`cargo xtask dev p2-measure` runs the transcript measurement `counting::measure_transcript_write` (one run, 50 commits, each
appending a 10 KB message) against the stack. Per store it prints:

- PostgreSQL: `pg_relation_size` and `pg_total_relation_size` of the run and journal tables, the `pg_stat_wal` delta
  (PostgreSQL 14+);
- MongoDB: the `collStats` sizes and the WiredTiger block-manager and log deltas.

Run it by hand, before and after the P2 slices. It skips a store whose `ADAM_TEST_POSTGRES_URL` or
`ADAM_TEST_MONGODB_URI` is unset. Use a fresh database for absolute sizes. See [Testing](../../how-to/testing/other-checks.md).
