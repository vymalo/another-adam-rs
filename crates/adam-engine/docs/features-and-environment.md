# Features and environment

Two Cargo features, both off by default, and no environment variables. `mcp` brings the MCP client and its TLS, and the host's `allow_stdio` spawns processes, so
leave it off on a phone (above). `remote` turns on `adam-assembly/remote`: remote
(`a2a:`) subagents run through the A2A client `adam-agent` runs, which brings an HTTP client and TLS, so the embedded tree
check holds without it and fails with it (its self-test plants it). With it, the bearer of `auth: bearer:VAR` is read
from `EngineBuilder::secrets` (never from files or logs; a missing one refuses `start` with `Error::RemoteAuth`), and a
plain `http` remote that is not this machine is refused with `Error::RemoteUrl` unless the host calls
`EngineBuilder::allow_insecure_remotes(true)` (the equivalent of `A2A_ALLOW_INSECURE_REMOTES`). Without the feature `start`
refuses an agent that names a remote subagent. `tests/remote.rs` runs a round against an in-process A2A server and the two
refusals. The example reads `MODEL_BASE_URL`, `MODEL_API_KEY` and `MODEL` (its
`main.rs`, not the engine), and `tests/resume_process.rs` reads `ADAM_ENGINE_TEST_RESUME_CHILD` and `ADAM_ENGINE_TEST_RESUME_FIXED_ID` in the child it starts.
