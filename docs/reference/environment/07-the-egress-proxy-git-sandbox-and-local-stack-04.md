# The egress proxy, the git sandbox and the local stack (4)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_BASE_URL`, `MODEL`, `MODEL_API_KEY`, `MODEL_AUTH`, `MODEL_OAUTH_ISSUER`, `MODEL_OAUTH_CLIENT_ID`, `MODEL_OAUTH_SCOPE`, `DEFAULT_MODEL_CONTEXT_WINDOW` | read only with `-f dev/compose.real-model.yaml`: the real model of the `agent` and the `coder` (`MODEL_BASE_URL` and `MODEL` required; a key, or `MODEL_AUTH=device` with an issuer and a client). Export the key in your shell rather than writing it in `.env` | unset; `key`; `131072` for the window |
| `CODER_AGENT_DIR`, `AGENT_FOLDER` | the agent folders mounted at `/etc/adam/agent` | `./crates/adam-coder/agent`, `./dev/agents/assistant/agent` |

## Tests

| Variable | Meaning |
|---|---|
| `ADAM_TEST_POSTGRES_URL`, `ADAM_TEST_MONGODB_URI`, `ADAM_TEST_REDIS_URL` | the database suites; skipped when unset |
| `ADAM_TEST_TABLE_PREFIX`, `ADAM_TEST_MONGO_COLLECTION_PREFIX` | the Postgres table prefix (`adam_test_`) and the MongoDB collection prefix (`adam_`) the store suite and the transcript measurement write to; set the same value on `cargo xtask dev p2-measure` |
| `ADAM_TEST_REQUIRE_DB=1` | a suite whose variable is unset **fails** instead of skipping (CI sets it) |
| `ADAM_TEST_MOCK_OPENAI_URL`, `ADAM_TEST_MOCK_GITHUB_URL`, `ADAM_TEST_MOCK_GITHUB_MCP_URL` | the tests of the real clients against the compose mocks |
