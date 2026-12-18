# Testing: run the tests

Part of [testing](../testing.md).

```sh
docker compose up -d --wait        # postgres, mongodb, redis and the mocks
export ADAM_TEST_POSTGRES_URL=postgres://postgres:postgres@127.0.0.1:5432/adam_test
export ADAM_TEST_MONGODB_URI=mongodb://127.0.0.1:27017
export ADAM_TEST_REDIS_URL=redis://127.0.0.1:6379
export ADAM_TEST_MOCK_OPENAI_URL=http://127.0.0.1:8081      # the mock's root, no /v1
export ADAM_TEST_MOCK_GITHUB_URL=http://127.0.0.1:8082
cargo test --workspace
```

A database suite is **skipped when its variable is unset**, so `cargo test` works with no databases (only the
in-memory store runs). The same holds for the `wiremock_compose.rs` tests of `adam-model-responses`,
`adam-code-host-github` and `adam-mcp` (which also reads `ADAM_TEST_MOCK_GITHUB_MCP_URL` and
`ADAM_TEST_MOCK_IMAGE_MCP_URL`). Suites isolate cases by agent name, so they share one database with no cleanup.

**CI must not pass by skipping.** `ADAM_TEST_REQUIRE_DB=1` makes a suite with an unset variable **fail**; CI sets it
wherever the databases are. Gate a new database test with `adam_core::testing::test_env("ADAM_TEST_...")`.

Two worktrees can run the stack at once: override the shared host ports for the second
([two stacks](../run-locally/two-stacks-side-by-side.md)).
