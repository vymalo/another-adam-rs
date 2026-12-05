# Environment variables: the egress proxy, the git sandbox and the local stack

One part of the [environment variables](../environment.md) reference.

## Egress proxy (`adam-egress`)

The HTTPS-only proxy of the coder image (`bin/adam-egress`, [its README](../../../bin/adam-egress/README.md)). It reads
nothing of the rows above. Source: `bin/adam-egress/src/config.rs`. Problems are reported all at once (exit 78).

| Variable | Meaning | Default |
|---|---|---|
| `EGRESS_LISTEN` | the address to listen on | `0.0.0.0:3128` |
| `EGRESS_ALLOW_FILE` | a file of allowed hosts, one per line; `#` starts a comment; blank lines are ignored; must be a readable file | unset |
| `EGRESS_ALLOW` | allowed hosts, comma-separated; added to the file's. `example.com` is that host, `.example.com` every subdomain of it and not the apex. An entry that is neither (`*.example.com`, a URL, an IP address) is exit 78, and so is an empty list: **at least one host is required** | unset |
| `EGRESS_PORTS` | the ports a `CONNECT` may name, comma-separated | `443` |
| `EGRESS_DENY_CIDRS` | IPv4 ranges (`10.96.0.0/12`) never connected to, on top of the built-in private, loopback, link-local, shared, multicast, documentation and reserved ranges: the cluster's own. A bad range is exit 78; an IPv6 range is accepted and has no effect, since every IPv6 address is dropped | unset |
| `EGRESS_IDLE_SECS` | a tunnel that moves no byte for this long is closed (1 to 86400) | `300` |
| `EGRESS_MAX_CONNECTIONS` | connections served at once; the next gets `503` (1 to 1000000) | `1024` |
| `RUST_LOG` | log filter; JSON logs on stdout | `info` |

## Git sandbox (`adam-git-sandbox`, `adam-git`)

The server that runs the coder's local `git` where no secret is readable, and the relay that stands in for `git`
(`crates/adam-git-sandbox`, [its README](../../../crates/adam-git-sandbox/README.md)). Both ship in the coder image. The
server reads nothing of the rows above; the coder reads `GIT_SANDBOX_SOCKET` (above). Source:
`crates/adam-git-sandbox/src/config.rs`. Problems are reported all at once (exit 78).

| Variable | Read by | Meaning | Default |
|---|---|---|---|
| `GIT_SANDBOX_LISTEN` | the server | the Unix socket to listen on: an absolute path, made with mode `0600`. A path that exists and is not a socket, or a socket a server answers on, is exit 71; a socket nobody answers on is replaced | required |
| `GIT_SANDBOX_ROOT` | the server | the work volume: an absolute path of an existing directory. A command runs in a directory below it (no link at any component) and nowhere else. It is the coder's `WORKSPACE_ROOT`, at the same path | required |
| `GIT_SANDBOX_GIT` | the server | the `git` to run: an absolute path of an executable file. The server runs this program and no other | the first `git` on `PATH`, found once at startup |
| `GIT_SANDBOX_MAX_COMMANDS` | the server | commands run at once (1 to 4096); the next waits | `64` |
| `RUST_LOG` | the server | log filter; JSON logs on stdout | `info` |
| `GIT_SANDBOX_SOCKET` | the relay `adam-git` | the server's socket (an absolute path). Unset: `adam-git` says so and ends with 78; it never runs git itself | required by the relay |

## Local stack (`compose.yaml`)

Put these in a `.env` next to `compose.yaml`.

| Variable | Meaning | Default |
|---|---|---|
| `POSTGRES_PORT`, `MONGODB_PORT` | host ports of the databases | `5432`, `27017` |
| `MOCK_OPENAI_PORT`, `MOCK_GITHUB_PORT`, `MOCK_GITHUB_MCP_PORT`, `MOCK_IMAGE_MCP_PORT`, `GIT_SERVER_PORT` | host ports of the mocks | `8081`, `8082`, `8085`, `8086`, `8083` |
| `CODER_PORT`, `AGENT_PORT` | host ports of the coder and the general agent | `8080`, `8084` |
| `ADAM_BUILD_REVISION` | build argument, not a runtime variable: the commit baked into both binaries, shown on the card as the version's `+<sha7>` and in `build/v1` ([ADR 0028](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0028-the-card-says-which-build-answers.md)). Unset says `unknown` | unset |
| `CODER_IMAGE` | image of both agents; with `--no-build` runs a prebuilt one | `adam-rs/coder:dev` |
| `CODER_MODEL`, `AGENT_MODEL` | the scripted models | `mock-coder`, `mock-assistant` |
| `AGENT_MCP_ALLOW_INSECURE` | `MCP_ALLOW_INSECURE` of the `agent` service: plain `http` to another container, for a folder whose `mcp.json` names a mock (the painter); development only | `false` |
| `MODEL_BASE_URL`, `MODEL`, `MODEL_API_KEY`, `MODEL_AUTH`, `MODEL_OAUTH_ISSUER`, `MODEL_OAUTH_CLIENT_ID`, `MODEL_OAUTH_SCOPE`, `DEFAULT_MODEL_CONTEXT_WINDOW` | read only with `-f dev/compose.real-model.yaml`: the real model of the `agent` and the `coder` (`MODEL_BASE_URL` and `MODEL` required; a key, or `MODEL_AUTH=device` with an issuer and a client). Export the key in your shell rather than writing it in `.env` | unset; `key`; `131072` for the window |
| `CODER_AGENT_DIR`, `AGENT_FOLDER` | the agent folders mounted at `/etc/adam/agent` | `./crates/adam-coder/agent`, `./dev/agents/assistant/agent` |

## Tests

| Variable | Meaning |
|---|---|
| `ADAM_TEST_POSTGRES_URL`, `ADAM_TEST_MONGODB_URI`, `ADAM_TEST_REDIS_URL` | the database suites; skipped when unset |
| `ADAM_TEST_TABLE_PREFIX`, `ADAM_TEST_MONGO_COLLECTION_PREFIX` | the Postgres table prefix (`adam_test_`) and the MongoDB collection prefix (`adam_`) the store suite and the transcript measurement write to; set the same value on `dev/p2-measure.sh` |
| `ADAM_TEST_REQUIRE_DB=1` | a suite whose variable is unset **fails** instead of skipping (CI sets it) |
| `ADAM_TEST_MOCK_OPENAI_URL`, `ADAM_TEST_MOCK_GITHUB_URL`, `ADAM_TEST_MOCK_GITHUB_MCP_URL` | the tests of the real clients against the compose mocks |
| `ADAM_TEST_KUBECONFIG`, `ADAM_TEST_REQUIRE_KUBERNETES=1` | the cluster test of `adam-env-kubernetes` (more `ADAM_TEST_KUBE_*`, among them `ADAM_TEST_KUBE_ISOLATION_MIRROR` and `_ADMIN` for the isolation scenario, in `crates/adam-env-kubernetes/tests/cluster.rs`) |
| `ADAM_TEST_LANGUAGE_SERVERS=1`, `ADAM_TEST_REQUIRE_LANGUAGE_SERVERS=1` | the suite of the real language servers (`crates/adam-coder/tests/real_language_servers.rs`); a language whose server is not on `PATH` is skipped, and the second fails instead of skipping for a server the image has (and turns the suite on; the six of ADR 0091 are skipped until its slice L2). The `image` job of `.github/workflows/coder.yml` runs it in the built image with the second |
| `ADAM_TEST_STDIO_SILENCE_SECS` | seconds of silence with stdin open in the framed-stdio tests (local, run pod); default 20 |
| `ADAM_TEST_REQUIRE_SYSTEMD=1` | `adam-confine`'s scope tests (`crates/adam-confine/tests/conformance.rs`) **fail** instead of skipping when the machine has no systemd user manager that delegates the memory, cpu and pids controllers (the `confine` job of `.github/workflows/ci.yml` sets it) |
| `ADAM_TEST_REQUIRE_MOUNTS=1` | `deploy/coder/tests/git-in-run-pod.sh` (git under a run pod's mounts) fails instead of skipping when it cannot make a mount namespace (CI sets it) |
| `ADAM_TEST_OPENAI_BASE_URL`, `ADAM_TEST_OPENAI_API_KEY`, `ADAM_TEST_OPENAI_MODEL` | a live model for `adam-model-openai/tests/live.rs` and `adam-model-responses/tests/live.rs` (the model of the second reasons by default: `gpt-5-mini`) |
| `ADAM_TEST_OPENCODE=1` | the live OpenCode test of `adam-acp` (a library no binary uses now) |
| `ADAM_ENGINE_TEST_RESUME_CHILD` | set by `crates/adam-engine/tests/resume_process.rs` on the child process it starts (the store's directory); never set it yourself |
| `ADAM_ENGINE_TEST_RESUME_FIXED_ID` | set by the same test on the child it starts when both halves use the fixed worker id; never set it yourself |
| `ADAM_TRYBUILD=1` | the rustc-worded half of the `#[tool]` compile tests |
| `ADAM_UPDATE_GOLDEN=1` | regenerate the codegen golden of `adam-agent-fs` |

See [Testing](../../how-to/testing.md).
