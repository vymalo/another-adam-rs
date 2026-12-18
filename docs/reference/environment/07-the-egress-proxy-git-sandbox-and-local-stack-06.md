# The egress proxy, the git sandbox and the local stack (6)

| Variable | Meaning |
|---|---|
| `ADAM_TEST_OPENAI_BASE_URL`, `ADAM_TEST_OPENAI_API_KEY`, `ADAM_TEST_OPENAI_MODEL` | a live model for `adam-model-openai/tests/live.rs` and `adam-model-responses/tests/live.rs` (the model of the second reasons by default: `gpt-5-mini`) |
| `ADAM_TEST_OPENCODE=1` | the live OpenCode test of `adam-acp` (a library no binary uses now) |
| `ADAM_ENGINE_TEST_RESUME_CHILD` | set by `crates/adam-engine/tests/resume_process.rs` on the child process it starts (the store's directory); never set it yourself |
| `ADAM_ENGINE_TEST_RESUME_FIXED_ID` | set by the same test on the child it starts when both halves use the fixed worker id; never set it yourself |
| `ADAM_TRYBUILD=1` | the rustc-worded half of the `#[tool]` compile tests |
| `ADAM_UPDATE_GOLDEN=1` | regenerate the codegen golden of `adam-agent-fs` |

See [Testing](../../how-to/testing.md).
