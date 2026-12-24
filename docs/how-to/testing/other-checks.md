# Testing: other checks

Part of [testing](../testing.md).

| Check | Command |
|---|---|
| chart render guarantees | `cargo xtask chart render-check` (CI adds kubeconform and golden renders), `cargo test --manifest-path tools/xtask/Cargo.toml bump_tag` |
| shell scripts | `shellcheck deploy/coder/tests/*.sh docker/coder/test/*.sh dev/*.sh` |
| a model mock's streamed twin | `cargo test -p adam-model-responses --test wiremock_compose` (plays every script both ways) |
| the transcript write measurement | `cargo test -p adam-store-testkit -p adam-store-postgres -p adam-store-mongodb measure_the_transcript_write -- --exact --nocapture` prints one `p2-measure:` line per adapter and asserts the S0 bound (ADR 0055) |
| what a transcript-shaped run costs | `ADAM_TEST_POSTGRES_URL=... ADAM_TEST_MONGODB_URI=... sh dev/p2-measure.sh` runs 50 commits and prints relation sizes, the `pg_stat_wal` delta, `collStats` sizes and WiredTiger deltas. A store with an unset variable is skipped. Use a fresh database for absolute sizes |

Image checks: [image smoke tests](image-smoke-tests.md).
