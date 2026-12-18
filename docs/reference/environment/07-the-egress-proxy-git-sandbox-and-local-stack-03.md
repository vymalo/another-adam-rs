# The egress proxy, the git sandbox and the local stack (3)

| Variable | Read by | Meaning | Default |
|---|---|---|---|
| `GIT_SANDBOX_SOCKET` | the relay `adam-git` | the server's socket (an absolute path). Unset: `adam-git` says so and ends with 78; it never runs git itself | required by the relay |

## Local stack (`compose.yaml`)

Put these in a `.env` next to `compose.yaml`.

| Variable | Meaning | Default |
|---|---|---|
| `POSTGRES_PORT`, `MONGODB_PORT` | host ports of the databases | `5432`, `27017` |
| `MOCK_OPENAI_PORT`, `MOCK_GITHUB_PORT`, `MOCK_GITHUB_MCP_PORT`, `MOCK_IMAGE_MCP_PORT`, `GIT_SERVER_PORT` | host ports of the mocks | `8081`, `8082`, `8085`, `8086`, `8083` |
| `CODER_PORT`, `AGENT_PORT` | host ports of the coder and the general agent | `8080`, `8084` |
| `ADAM_BUILD_REVISION` | build argument, not a runtime variable: the commit baked into both binaries, shown on the card as the version's `+<sha7>` and in `build/v1` (ADR 0028). Unset says `unknown` | unset |
| `CODER_IMAGE` | image of both agents; with `--no-build` runs a prebuilt one | `adam-rs/coder:dev` |
| `CODER_MODEL`, `AGENT_MODEL` | the scripted models | `mock-coder`, `mock-assistant` |
| `AGENT_MCP_ALLOW_INSECURE` | `MCP_ALLOW_INSECURE` of the `agent` service: plain `http` to another container, for a folder whose `mcp.json` names a mock (the painter); development only | `false` |
